//! What may have written a word of a variable in the frame that the text reads.
//!
//! The debug information says which bytes a variable has, and not from where
//! to where in the function it has them: a compiler puts what the source does
//! not name, `Hire(n).get()`, into the bytes of a variable that is not used any
//! more, or not yet. So that a word is read as a pointer the variable has there
//! takes more: on every way to the line, the last that may have written the word
//! is a call given the address of an object that has such a pointer in the word,
//! or a store of one. [`Touches::before`] finds the last of each way.

use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

use super::kept_words::{self, Seen};
use super::places::{self, Lines};

/// The steps all searches of one function may take.
pub(super) const MAX_STEPS: usize = 1 << 20;

/// What a line may do to what is in the frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Touch {
    /// A call of this number has the address as this argument.
    Given { at: i64, call: usize, index: usize },
    /// An address goes where no callee and no type is told, or for a reason.
    Held(i64),
    /// The write of this number of [`super::flow::Body::frame_writes`].
    Kept { at: i64, write: usize },
    /// Bytes are set to zero.
    Zero { at: i64, bytes: i64 },
    /// Bytes are written another way.
    Written { at: i64, bytes: i64 },
}

/// What a touch says of a word.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Says {
    /// It leaves there what is looked for, or null.
    Leaves { null: bool },
    /// It does not write there.
    Nothing,
    /// The same, if the object it is given is of no class derived from the one
    /// it takes: a virtual function may write all of it.
    Alone,
    /// Something else may be there from it on.
    Other,
}

/// An argument: where it stands in the line, the number of its call, its index.
pub(super) type Given = (Range<usize>, usize, usize);

/// What the lines of a body do to what is in the frame.
#[derive(Debug, Clone, Default)]
pub(crate) struct Touches {
    /// By the line.
    lines: BTreeMap<usize, Vec<Touch>>,
    /// The lines that do so on each run.
    sure: HashSet<usize>,
    /// For each line of the body, those that may run before it.
    before: Vec<Vec<usize>>,
    first: usize,
}

impl Touches {
    /// What `codes`, the lines without their comments, do. `calls` has the
    /// arguments of the calls of each line and `writes` the lines of the stores
    /// of a whole word. None where an address is not a constant from the stack
    /// pointer.
    pub(super) fn read(
        codes: &[Option<String>],
        order: &Lines,
        calls: &BTreeMap<usize, Vec<Given>>,
        writes: &BTreeMap<usize, usize>,
    ) -> Option<Touches> {
        let mut lines: BTreeMap<usize, Vec<Touch>> = BTreeMap::new();
        let mut sure = HashSet::new();
        for (line, code) in codes.iter().enumerate().skip(order.first()) {
            let code = code.as_deref()?;
            let given = calls.get(&line).map(Vec::as_slice).unwrap_or_default();
            let mut all = Vec::new();
            for (range, seen) in kept_words::seen(code) {
                all.extend(match seen {
                    Seen::Computed => return None,
                    Seen::Read { .. } => None,
                    Seen::Write { at, bytes: 8 } if writes.contains_key(&line) => {
                        let write = writes[&line];
                        Some(Touch::Kept { at, write })
                    }
                    Seen::Write { at, bytes } => {
                        let value = code[range.end..].trim().strip_prefix('=').map(str::trim);
                        Some(if value == Some("0;") {
                            Touch::Zero { at, bytes }
                        } else {
                            Touch::Written { at, bytes }
                        })
                    }
                    Seen::Other { at, .. } if code[..range.start].ends_with('&') => {
                        Some(Touch::Held(at))
                    }
                    Seen::Other { at, bytes } => Some(Touch::Written { at, bytes }),
                    Seen::Address(at) => {
                        let call = given.iter().find(|(argument, ..)| *argument == range);
                        Some(match call {
                            Some(&(_, call, index)) => Touch::Given { at, call, index },
                            None => filled(code, &range, at).unwrap_or(Touch::Held(at)),
                        })
                    }
                });
            }
            if !all.is_empty() {
                if places::runs_whole(code) {
                    sure.insert(line);
                }
                lines.insert(line, all);
            }
        }
        let mut before: Vec<Vec<usize>> = vec![Vec::new(); order.next().len()];
        for (line, next) in order.next().iter().enumerate() {
            for &next in next {
                if let Some(before) = before.get_mut(next) {
                    before.push(line);
                }
            }
        }
        Some(Touches {
            lines,
            sure,
            before,
            first: order.first(),
        })
    }

    /// Everything a line does, with the line.
    pub(super) fn all(&self) -> impl Iterator<Item = (usize, Touch)> + '_ {
        (self.lines.iter()).flat_map(|(&line, all)| all.iter().map(move |&touch| (line, touch)))
    }

    /// Whether on every way to `line` the last touch that `says` anything says
    /// that it leaves what is looked for, on one way not null.
    pub(super) fn before(
        &self,
        line: usize,
        left: &mut usize,
        mut says: impl FnMut(usize, Touch) -> Says,
    ) -> bool {
        let Some(start) = line.checked_sub(self.first) else {
            return false;
        };
        let mut met = HashSet::new();
        let mut work = vec![start];
        let mut some = false;
        while let Some(at) = work.pop() {
            let (Some(before), false) = (self.before.get(at), at == 0) else {
                // What is there at the entry is nobody's.
                return false;
            };
            for &from in before {
                if !met.insert(from) {
                    continue;
                }
                let Some(now) = left.checked_sub(1) else {
                    return false;
                };
                *left = now;
                let line = from + self.first;
                let mut leaves = false;
                for &touch in self.lines.get(&line).into_iter().flatten() {
                    match says(line, touch) {
                        Says::Leaves { null } => {
                            leaves = true;
                            some |= !null;
                        }
                        Says::Nothing => {}
                        Says::Alone | Says::Other => return false,
                    }
                }
                if !leaves || !self.sure.contains(&line) {
                    work.push(from);
                }
            }
        }
        some
    }
}

/// What `memset(rsp - 0x40, 0, 0x30)` does, its first argument at `range`.
fn filled(code: &str, range: &Range<usize>, at: i64) -> Option<Touch> {
    let before = code[..range.start].strip_suffix("memset(")?;
    if before.ends_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '$')) {
        return None;
    }
    let rest = &code[range.end..];
    let (value, rest) = rest.strip_prefix(", ")?.split_once(", ")?;
    let bytes = super::operand::number(rest.split([')', ' ']).next()?)?;
    let bytes = i64::try_from(bytes).ok()?;
    Some(if value == "0" {
        Touch::Zero { at, bytes }
    } else {
        Touch::Written { at, bytes }
    })
}
