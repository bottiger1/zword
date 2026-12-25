//! Constant addresses printed as what they point at (semantic profiles with
//! `PassSet::CONSTANT_LITERALS`, docs/pseudocode-semantics.md "Constant
//! addresses").
//!
//! A constant of a function whose every use reads it as an address (a call
//! argument, a returned or stored value, a load or store address, an offset
//! base, an equality comparison) and that points at the start of a string
//! of a read-only string section prints as that string's C literal; one that
//! points into a data object a symbol table or a PE export names prints as
//! `&name`, with `+ offset` for an interior address. Every other constant
//! keeps its address.
//!
//! What is observed and what is inferred: the bytes of the string and the
//! name of the symbol are read from the image; that the constant is used as
//! a pointer to them is inferred from its uses. The printed token carries
//! the constant's own origin and address (entity `address`) with basis
//! `assumed`, and the text keeps the address in a comment after it, so the
//! citation stays checkable. A string is read only from a section that is
//! neither writable nor executable: the bytes cannot change at run time.
//!
//! Each rendered constant is one token, as the address it replaces was, so
//! the derived documents a replay of the recorded callee answers checks
//! (which do not record these answers) are the same either way.
//!
//! The work is bounded per function: at most [`MAX_CONSTANTS`] constants
//! are looked up and at most [`MAX_BYTES`] section bytes read.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use super::address_constants::AddressModel;
use super::calls::CalleeSource;
use super::hir::{Class, Function, Op, Pred, Target, Terminator, ValueId};
use super::names::AddressName;
use crate::ir::BinaryOp;

/// Distinct constants looked up per function.
pub const MAX_CONSTANTS: usize = 4096;
/// Section bytes read per function.
pub const MAX_BYTES: usize = 2 * 1024 * 1024;
/// Bytes searched for the end of one string.
pub const MAX_STRING_BYTES: usize = 4096;
/// Bytes read first for one string; a longer one is read again whole.
const FIRST_READ_BYTES: usize = 256;
/// Characters of a string printed; a longer one is cut and says so.
pub const MAX_SHOWN_CHARS: usize = 200;
/// The data a rendered address names, with the distance into it:
/// `&table`, `(uint64_t)&table` and `((uint64_t)&table + 0x8)`.
fn data_name(text: &str) -> Option<&str> {
    let name = &text[text.find('&')? + 1..];
    let name = name.strip_suffix(')').unwrap_or(name);
    let (object, distance) = name.split_once(" + ").unwrap_or((name, "0x0"));
    (identifier(object) && distance.starts_with("0x")).then_some(name)
}

/// Words of a pointer table whose strings are shown.
const MAX_POINTED: u64 = 4;
/// Uses followed from one constant through phis, selects and extensions.
const MAX_FLOW_STEPS: usize = 256;
/// Strings compared by address looked for in the image's others, for one
/// function.
const MAX_SOLE_STRINGS: usize = 32;
/// Longest data name printed.
const MAX_NAME_BYTES: usize = 160;
/// Constants below this are not taken for addresses.
const MIN_ADDRESS: u64 = 0x1000;

/// Bytes of a read-only string section from an address on (observed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringWindow {
    pub bytes: Vec<u8>,
    /// The byte before the address; none at the start of its section.
    pub previous: Option<u8>,
    /// The section holds nothing but NUL-terminated strings (Mach-O
    /// `__cstring`, ELF merged strings): any byte starts one.
    pub pure: bool,
    /// UTF-16 strings are looked for (PE, where `wchar_t` is 16 bits).
    pub wide: bool,
}

/// The image's read-only strings and named data.
pub trait LiteralSource {
    /// Up to `max` bytes of a read-only string section from `address` on.
    fn string_window(&self, address: u64, max: usize) -> Option<StringWindow>;
    /// As `string_window`, for the readable-structure layer: also the
    /// image's log-format strings, and the shared tail of a longer string
    /// reads as starting after a NUL.
    fn layer_string_window(&self, address: u64, max: usize) -> Option<StringWindow> {
        self.string_window(address, max)
    }
    /// The data object a symbol table or export names at or around
    /// `address`: its start and name. An interior address is answered only
    /// inside an object whose symbol gives its size.
    fn data_symbol(&self, address: u64) -> Option<(u64, String)>;
    /// The address the word at `slot` holds when the image is loaded
    /// (observed), and whether code may write another one there.
    fn loaded_pointer(&self, _slot: u64) -> Option<(u64, bool)> {
        None
    }
    /// Whether the loader changes an address the file has at `slot`
    /// (observed).
    fn relocated(&self, _slot: u64) -> bool {
        false
    }
    /// Whether the string of `len` bytes at `address`, of characters `unit`
    /// bytes wide, starts nowhere else in the image's read-only strings.
    /// `false` where that is not known.
    fn only_string(&self, _address: u64, _len: usize, _unit: usize) -> bool {
        false
    }
    /// Exactly `len` bytes at `address` of a section that is neither
    /// writable nor executable (observed); `None` elsewhere.
    fn read_only_bytes(&self, _address: u64, _len: usize) -> Option<Vec<u8>> {
        None
    }
}

/// Loads of a constant address read per function by [`read_only_loads`].
pub const MAX_READ_ONLY_LOADS: usize = 256;

/// Record in `function.read_only` what each load of 4, 8 or 16 bytes at a
/// constant address of a read-only section reads (at most
/// [`MAX_READ_ONLY_LOADS`] loads, in block order).
pub(crate) fn read_only_loads(function: &mut Function, callees: &dyn CalleeSource) {
    let Some(source) = callees.constant_literals() else {
        return;
    };
    // The constant addresses the function itself stores to: a load of
    // bytes one of them writes is no read of the image's data, whatever
    // the page protection says.
    let stored: Vec<(u64, u64)> = function
        .blocks
        .iter()
        .flat_map(|block| block.body.iter().copied())
        .filter_map(|id| match function.value(id).op {
            Op::Store { addr, v, .. } => candidate(function, addr)
                .map(|address| (address, u64::from(function.value(v).bits.div_ceil(8)))),
            _ => None,
        })
        .collect();
    let mut found = std::collections::BTreeMap::new();
    let mut asked = 0;
    'blocks: for block in &function.blocks {
        for &id in &block.body {
            let value = function.value(id);
            let Op::Load { addr, .. } = value.op else {
                continue;
            };
            if value.class != Class::Int || !matches!(value.bits, 32 | 64 | 128) {
                continue;
            }
            let Some(address) = candidate(function, addr) else {
                continue;
            };
            if function.value(addr).bits != 64 {
                continue;
            }
            if asked >= MAX_READ_ONLY_LOADS {
                break 'blocks;
            }
            asked += 1;
            let len = usize::from(value.bits / 8);
            if stored.iter().any(|&(start, width)| {
                start < address.saturating_add(len as u64) && address < start.saturating_add(width)
            }) {
                continue;
            }
            let Some(bytes) = source.read_only_bytes(address, len) else {
                continue;
            };
            if bytes.len() != len {
                continue;
            }
            let mut word = [0_u8; 16];
            word[..len].copy_from_slice(&bytes);
            found.insert(id, u128::from_le_bytes(word));
        }
    }
    function.read_only = found;
}

/// What a rendered constant is printed as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A string literal (observed bytes).
    String,
    /// A data symbol's name (observed name).
    Name,
}

/// One rendered constant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The printed expression: one token.
    pub text: String,
    pub shape: Shape,
    /// The constant: the address the text stands for.
    pub address: u64,
    /// Plain text after the token: the address, and for a cut string its
    /// length.
    pub comment: String,
}

impl Shown {
    /// Say in the comment after the address which string is there. The text
    /// is the address: some use reads it (`Uses::identity`), and a literal is
    /// another object.
    pub(crate) fn hold(&mut self, literal: &Literal) {
        let mut text = literal.text.clone();
        if let Some(length) = literal.truncated {
            let _ = write!(text, ", truncated, {length} bytes");
        }
        self.comment = match self.comment.strip_suffix(" */") {
            Some(comment) => format!("{comment}, {text} */"),
            None => format!(" /* {text} */"),
        };
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Constants rendered as strings and as names.
    pub strings: u32,
    pub names: u32,
    /// Constants looked up and section bytes read.
    pub examined: u32,
    pub bytes_read: u32,
    /// A bound of the function was reached: later constants keep their
    /// addresses.
    pub limited: bool,
}

/// The rendered constants of one function, by value.
#[derive(Debug, Clone, Default)]
pub struct Constants {
    shown: HashMap<ValueId, Shown>,
    pub stats: Stats,
    /// The constants a later layer's rule printed (`Hook`).
    hooked: HashSet<ValueId>,
    /// Addresses a later layer names only where the text reads or writes
    /// through them (`*(T *)&g_X`): no other rule sees them as printed.
    places: HashMap<ValueId, Shown>,
    /// What the image has at the address a number equals, as a comment for
    /// after the number: nothing shows that it is the address
    /// (`address_constants::needs_use`).
    notes: HashMap<ValueId, String>,
    /// Some string printed as its literal is compared by address.
    compared: bool,
    /// The constants the function only reads or writes through.
    accessed: HashSet<ValueId>,
    /// The strings behind the pointers of the data the function names, by
    /// its address (`add_pointed`), after its name.
    pointed: Vec<(u64, String)>,
}

impl Constants {
    /// The comment printed after the number `value`.
    pub fn note(&self, value: ValueId) -> Option<&str> {
        self.notes.get(&value).map(String::as_str)
    }

    /// Print as numbers, with the name in a comment, the constants that
    /// `keep` does not find used as addresses.
    fn demote(&mut self, function: &Function, keep: impl Fn(ValueId) -> bool) {
        let demoted: Vec<ValueId> = self
            .shown
            .keys()
            .copied()
            .filter(|&id| super::address_constants::needs_use(function, id) && !keep(id))
            .collect();
        for id in demoted {
            let Some(shown) = self.shown.remove(&id) else {
                continue;
            };
            self.hooked.remove(&id);
            match shown.shape {
                Shape::String => self.stats.strings -= 1,
                Shape::Name => self.stats.names -= 1,
            }
            let text = shown
                .text
                .replace("(uint64_t)", "")
                .replace("(uint32_t)", "")
                .replace("*/", "* /");
            let text = text
                .strip_prefix('(')
                .and_then(|text| text.strip_suffix(')'))
                .unwrap_or(&text);
            self.notes.insert(id, format!(" /* {text} */"));
        }
    }

    pub fn get(&self, value: ValueId) -> Option<&Shown> {
        self.shown.get(&value)
    }

    /// The texts of the constants printed as a name, and the notes after
    /// numbers.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.shown
            .values()
            .chain(self.places.values())
            .filter(|shown| shown.shape == Shape::Name)
            .map(|shown| shown.text.as_str())
            .chain(self.notes.values().map(String::as_str))
    }

    pub fn contains(&self, value: ValueId) -> bool {
        self.shown.contains_key(&value)
    }

    /// Whether a later layer's rule (`Hook`), not one of this module,
    /// printed the constant.
    pub fn hooked(&self, value: ValueId) -> bool {
        self.hooked.contains(&value)
    }

    /// How a constant the text reads or writes through prints there.
    pub fn place(&self, value: ValueId) -> Option<&Shown> {
        self.places.get(&value)
    }

    pub(crate) fn set_places(&mut self, places: HashMap<ValueId, Shown>) {
        self.places = places;
    }

    /// Print each address of an image the loader moves that no other rule
    /// named, past their bounds too: data as `&g_X`, what is left by its
    /// distance from the image's header, `((uint64_t)&__ImageBase + 0x12f0)`.
    /// Its number is another one where the image is loaded.
    pub(crate) fn add_moved(&mut self, function: &Function, callees: &dyn CalleeSource) {
        let AddressModel::Relocated {
            header: Some(header),
        } = function.address_model
        else {
            return;
        };
        let unnamed: Vec<ValueId> = (0..function.values.len() as ValueId)
            .filter(|&id| {
                let value = function.value(id);
                matches!(value.op, Op::Const(_))
                    && matches!(value.bits, 32 | 64 | 128)
                    && super::address_constants::moves(function, id)
                    && !self.shown.contains_key(&id)
                    && !self.places.contains_key(&id)
            })
            .collect();
        if unnamed.is_empty() {
            return;
        }
        let users = users(function);
        for id in unnamed.into_iter().filter(|id| users.contains_key(id)) {
            let value = function.value(id);
            let Op::Const(constant) = value.op else {
                continue;
            };
            let uses = classify(function, &users, id);
            if uses.other {
                continue;
            }
            let data = |address| callees.address_name(address) == Some(AddressName::Data);
            let as_number = uses.value || uses.compare || uses.offset;
            if value.bits == 64 && !as_number && data(constant.get() as u64) {
                let address = constant.get() as u64;
                let shown = Shown {
                    text: format!("&g_{address:x}"),
                    shape: Shape::Name,
                    address,
                    comment: String::new(),
                };
                if uses.argument {
                    self.shown.insert(id, shown);
                } else {
                    self.places.insert(id, shown);
                }
                continue;
            }
            // As the names layer does within its bounds.
            if value.bits == 64
                && !uses.offset
                && !uses.address
                && callees.address_name(constant.get() as u64) == Some(AddressName::Code)
            {
                let address = constant.get() as u64;
                let cast = if as_number { "(uint64_t)" } else { "" };
                let shown = Shown {
                    text: format!("{cast}sub_{address:x}"),
                    shape: Shape::Name,
                    address,
                    comment: " /* inferred function start */".to_owned(),
                };
                self.shown.insert(id, shown);
                continue;
            }
            let named = |address: u64, bits: u16| {
                if data(address) {
                    return format!("(uint{bits}_t)&g_{address:x}");
                }
                let distance = address.wrapping_sub(header.address);
                let (sign, distance) = if bits == 32 {
                    ('+', distance & u64::from(u32::MAX))
                } else if (distance as i64) < 0 {
                    ('-', distance.wrapping_neg())
                } else {
                    ('+', distance)
                };
                if distance == 0 {
                    format!("(uint{bits}_t)&{}", header.name)
                } else {
                    format!("((uint{bits}_t)&{} {sign} {distance:#x})", header.name)
                }
            };
            let whole = constant.get();
            let text = if value.bits == 128 {
                let half = |lane: u8| {
                    let half = (whole >> (64 * u32::from(lane))) as u64;
                    if value.address >> lane & 1 == 1 {
                        named(half, 64)
                    } else {
                        format!("{half:#x}")
                    }
                };
                format!("__u128({}, {})", half(1), half(0))
            } else {
                named(whole as u64, value.bits)
            };
            self.stats.names += 1;
            self.shown.insert(
                id,
                Shown {
                    text,
                    shape: Shape::Name,
                    address: constant.get() as u64,
                    comment: if value.bits == 128 || data(whole as u64) {
                        String::new()
                    } else {
                        format!(" /* {whole:#x} */")
                    },
                },
            );
        }
    }

    /// What the text says of data it names whose words point to strings of
    /// read-only sections: the first [`MAX_POINTED`] words from there, as
    /// the image has them. A word code may write holds that string only
    /// until it does, which the text says (`initially`).
    pub(crate) fn add_pointed(&mut self, callees: &dyn CalleeSource) {
        let Some(source) = callees.constant_literals() else {
            return;
        };
        // A word the text only reads or writes is one pointer; an address it
        // computes with may start a table, which ends where the next data
        // it names starts.
        let mut addresses = std::collections::BTreeMap::new();
        for (id, shown) in self.places.iter().chain(&self.shown) {
            if shown.shape != Shape::Name {
                continue;
            }
            let Some(name) = data_name(&shown.text) else {
                continue;
            };
            let accessed = self.accessed.contains(id) || self.places.contains_key(id);
            let words = if accessed { 1 } else { MAX_POINTED };
            let held = addresses.entry(shown.address).or_insert((words, name));
            *held = (held.0.max(words), held.1.min(name));
        }
        let next: Vec<u64> = addresses.keys().copied().skip(1).collect();
        for (at, (&address, (words, name))) in addresses.iter().take(MAX_CONSTANTS).enumerate() {
            let room = next.get(at).map_or(u64::MAX, |next| (next - address) / 8);
            // One word more than is shown says whether the table goes on.
            let words = *words;
            let end = if words > 1 && room > words {
                words + 1
            } else {
                words.min(room)
            };
            let mut strings = Vec::new();
            let mut written = false;
            let mut length = 0;
            let mut more = false;
            for word in 0..end {
                let string = address
                    .checked_add(8 * word)
                    .and_then(|slot| source.loaded_pointer(slot))
                    .and_then(|(target, writable)| {
                        if source.relocated(target) {
                            return None;
                        }
                        let window = source.layer_string_window(target, FIRST_READ_BYTES)?;
                        let literal = string_literal(&window, target)?;
                        literal.truncated.is_none().then_some((literal, writable))
                    });
                let Some((literal, writable)) = string else {
                    break;
                };
                length += literal.text.len();
                if word == MAX_POINTED || word > 0 && length > MAX_SHOWN_CHARS {
                    more = true;
                    break;
                }
                written |= writable;
                strings.push(literal.text);
            }
            if strings.is_empty() {
                continue;
            }
            self.pointed.push((
                address,
                format!(
                    "{name}: {} {}{}",
                    if written { "initially" } else { "points to" },
                    strings.join(", "),
                    if more { ", ..." } else { "" },
                ),
            ));
        }
    }

    /// The data the text names whose words point to strings: its address,
    /// its name (first) and what the text says of it.
    pub(crate) fn pointed(&self) -> &[(u64, String)] {
        &self.pointed
    }

    /// Whether the text compares the address of a literal it prints.
    pub(crate) fn compares_a_literal(&self) -> bool {
        self.compared
    }

    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }
}

/// The kind and entity of a rendered constant's token: `string` for a
/// literal and `global` for a name, naming the constant's address.
pub fn token_of(shown: &Shown) -> (super::tokens::TokenKind, Option<super::tokens::EntityRef>) {
    let kind = match shown.shape {
        Shape::String => super::tokens::TokenKind::String,
        Shape::Name => super::tokens::TokenKind::Global,
    };
    (
        kind,
        Some(super::tokens::EntityRef::Address {
            address: shown.address,
        }),
    )
}

/// How the uses of a constant read it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Uses {
    /// Passed straight to a call.
    pub argument: bool,
    /// Returned, stored, or passed after a phi or select.
    pub value: bool,
    /// The address of a load or store.
    pub address: bool,
    /// An operand of an addition, or the left operand of a subtraction.
    pub offset: bool,
    /// The sum is the address of a load or store.
    pub indexed: bool,
    /// An operand of `==` or `!=`.
    pub compare: bool,
    /// Some use compares the address, or one stored where it is, with
    /// anything but null for `==` or `!=`. A literal stands for it where no
    /// other object of the image has the characters ([`sole`]).
    pub met: bool,
    /// Some use reads the address itself, not what is there: arithmetic, an
    /// order, a switch. No literal stands for it.
    pub identity: bool,
    /// Any other use: the constant is not read as a pointer.
    pub other: bool,
}

/// A later layer's rule for a constant no rule here prints (the names
/// layer, `super::names`): the constant, its address and width, how it is
/// used, and the names the text already gives a meaning.
pub(crate) type Hook<'a> = &'a dyn Fn(ValueId, u64, u16, Uses, &HashSet<String>) -> Option<Shown>;

/// A reader of a value: a value of a block or a block's terminator.
#[derive(Debug, Clone, Copy)]
pub(super) enum User {
    Value(ValueId),
    Terminator(u32),
}

/// The constants of `function` that print as strings or data names.
pub fn resolve(function: &Function, callees: &dyn CalleeSource) -> Constants {
    resolve_with(function, callees, false)
}

/// As `resolve`; with `function_starts` (the readable-structure layer) a
/// constant that is no data object's address and that a table or
/// discovery names as a function's start prints as that function's name
/// (`CalleeSource::function_start`).
pub fn resolve_with(
    function: &Function,
    callees: &dyn CalleeSource,
    function_starts: bool,
) -> Constants {
    resolve_hooked(
        function,
        callees,
        function_starts,
        None,
        &|_| false,
        &|_| Vec::new(),
    )
}

/// The bytes looked at for text behind the first NUL of a string.
pub(crate) const BESIDE_BYTES: usize = 256;
/// The largest count that text ending where it does is taken for one's.
const MAX_COUNTED: u64 = 200;

/// Whether the object whose first bytes are `bytes`, a string of `length`
/// characters with its NUL, may go on behind it: a call that takes it takes
/// one of `counts` too, `hash("ab\0cd", 5)`, which a literal up to the NUL has
/// not the bytes for. `whole`: no more memory is behind `bytes`.
///
/// A number beside a string is far more often none of its length, `f("size",
/// 0x40)`. One larger than the memory from there on is none; any other is
/// where the string has one character or none, which so few bytes do not show
/// to be one, and else
///
/// * where the first byte behind the NULs stands at an address no literal of
///   MSVC starts at (`apart`: the image has such literals only);
/// * where nothing but NULs is in the counted bytes; and
/// * where the counted bytes, or those with the next, end in a NUL, as those
///   of `sizeof` do, up to [`MAX_COUNTED`].
pub(crate) fn goes_on(
    bytes: &[u8],
    (length, unit): (usize, usize),
    address: u64,
    (whole, apart): (bool, bool),
    counts: &[u64],
) -> bool {
    counts.iter().any(|&count| {
        let Some(counted) = usize::try_from(count)
            .ok()
            .and_then(|count| count.checked_mul(unit))
            .filter(|&counted| counted > length * unit)
        else {
            return false;
        };
        if counted > bytes.len() && whole {
            return false;
        }
        if length <= 2 {
            return true;
        }
        let shown = &bytes[..counted.min(bytes.len())];
        let behind = shown.iter().skip(length * unit).position(|&byte| byte != 0);
        let Some(behind) = behind else {
            return true;
        };
        let behind = length * unit + behind / unit * unit;
        let nul = |at: usize| bytes[at * unit..].iter().take(unit).all(|&byte| byte == 0);
        apart && !(address + behind as u64).is_multiple_of(4)
            || count <= MAX_COUNTED
                && counted <= bytes.len()
                && (nul(count as usize - 1) || nul(count as usize))
    })
}

/// Whether more of the constant at `address` follows its first `length` bytes,
/// a string with its NUL, in an image of literals of MSVC's: it starts the
/// next at a multiple of 4.
pub(crate) fn followed_on(bytes: &[u8], length: usize, address: u64) -> bool {
    let next = (address + length as u64).next_multiple_of(4) - address;
    (bytes.iter().take(next as usize).skip(length)).any(|&byte| byte != 0)
}

/// [`goes_on`] for the string `window` starts with. `named`: whether a symbol
/// gives the object a name, which may then be larger than its text whatever
/// the count is.
pub(crate) fn window_goes_on(
    window: &StringWindow,
    address: u64,
    counts: &[u64],
    named: &dyn Fn() -> bool,
) -> bool {
    let bytes = &window.bytes;
    // A section of strings only ends each at its NUL.
    if counts.is_empty() || window.pure {
        return false;
    }
    let wide = window.wide && address.is_multiple_of(2) && bytes.get(1) == Some(&0);
    let unit = if wide { 2 } else { 1 };
    let end = bytes
        .chunks_exact(unit)
        .position(|unit| unit.iter().all(|&byte| byte == 0));
    end.is_some_and(|end| {
        let whole = bytes.len() < BESIDE_BYTES;
        let length = (end + 1, unit);
        let past = |&count: &u64| {
            count > end as u64 + 1
                && !(whole && count.saturating_mul(unit as u64) > bytes.len() as u64)
        };
        goes_on(bytes, length, address, (whole, window.wide), counts)
            || counts.iter().any(past) && named()
    })
}

/// As `resolve_with`; a constant of an address no data object starts at
/// or contains, and that no function start names, is then offered to
/// `hook`. `typed` says whether a prototype takes a constant as a pointer,
/// `counts` the numbers the calls a constant is passed to take with it.
pub(crate) fn resolve_hooked(
    function: &Function,
    callees: &dyn CalleeSource,
    function_starts: bool,
    hook: Option<Hook<'_>>,
    typed: &dyn Fn(ValueId) -> bool,
    counts: &dyn Fn(ValueId) -> Vec<u64>,
) -> Constants {
    let mut out = Constants::default();
    let Some(source) = callees.constant_literals() else {
        return out;
    };
    let users = users(function);
    // Candidates in the order the blocks read them, once each.
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for block in &function.blocks {
        let mut visit = |value: ValueId| {
            if candidate(function, value).is_some() && seen.insert(value) {
                candidates.push(value);
            }
        };
        for &id in block.phis.iter().chain(&block.body) {
            function.value(id).op.for_each_operand(&mut visit);
        }
        block.term.for_each_operand(&mut visit);
    }
    let reserved = reserved_names(function);
    let mut reached = HashSet::new();
    let mut candidates: Vec<(ValueId, u64, Uses)> = candidates
        .into_iter()
        .filter_map(|id| Some((id, candidate(function, id)?, classify(function, &users, id))))
        .collect();
    // An address is one object, whichever constant of it the uses read. A call
    // takes it too: what the function compares may be what a call was given,
    // `find(key, NONE) == NONE`, an iteration or a recursion later as well.
    let identities: HashSet<u64> = (candidates.iter())
        .filter(|(_, _, uses)| uses.identity)
        .map(|&(_, address, _)| address)
        .collect();
    let met: HashSet<u64> = (candidates.iter())
        .filter(|(_, _, uses)| uses.met)
        .map(|&(_, address, _)| address)
        .collect();
    let mut soles: HashMap<u64, bool> = HashMap::new();
    for (_, address, uses) in &mut candidates {
        uses.identity |= identities.contains(address);
        uses.met |= met.contains(address);
    }
    for (id, address, mut uses) in candidates {
        if uses.other {
            continue;
        }
        if uses.met && !uses.identity {
            // Few enough: each looks through the image's strings.
            let room = soles.len() < MAX_SOLE_STRINGS;
            let sole = *(soles.entry(address)).or_insert_with(|| {
                room && !(uses.address || uses.offset) && sole(source, address, function_starts)
            });
            uses.identity = !sole;
        }
        if uses.address || uses.indexed {
            reached.insert(id);
        }
        if uses.address
            && !(uses.indexed || uses.argument || uses.value || uses.compare || uses.offset)
        {
            out.accessed.insert(id);
        }
        if out.stats.examined as usize >= MAX_CONSTANTS
            || out.stats.bytes_read as usize >= MAX_BYTES
        {
            out.stats.limited = true;
            break;
        }
        out.stats.examined += 1;
        let bits = function.value(id).bits;
        // The bytes of an address the loader places there, the first of a
        // table of functions say, are no text: `3c 27 00 80 01`.
        let pointer = source.relocated(address);
        let string = (!uses.address && !uses.offset && !pointer)
            .then(|| {
                // A short read first: most strings end within it.
                let mut read = |max: usize| {
                    let max = max.min(MAX_BYTES - out.stats.bytes_read as usize);
                    let window = if function_starts {
                        source.layer_string_window(address, max)?
                    } else {
                        source.string_window(address, max)?
                    };
                    out.stats.bytes_read += window.bytes.len() as u32 + 1;
                    Some(window)
                };
                let window = read(FIRST_READ_BYTES)?;
                let ended = window.bytes.len() < FIRST_READ_BYTES
                    || (!window.wide && window.bytes.contains(&0));
                if let Some(literal) = string_literal(&window, address) {
                    return Some(literal);
                }
                if ended {
                    return None;
                }
                string_literal(&read(MAX_STRING_BYTES.saturating_add(2))?, address)
            })
            .flatten();
        // A literal is an object of its own, and ends at its NUL: where a use
        // reads the address, or may read on, the address stays, with the
        // string in its comment.
        let goes_on = || {
            let counts = counts(id);
            let window = (!counts.is_empty())
                .then(|| source.string_window(address, BESIDE_BYTES))
                .flatten();
            window.is_some_and(|window| {
                // An object with a name is as large as it is, not as its text.
                let named = || source.data_symbol(address).is_some();
                window_goes_on(&window, address, &counts, &named)
            })
        };
        let (string, held) = if uses.identity || string.is_some() && goes_on() {
            (None, string)
        } else {
            (string, None)
        };
        if let Some(literal) = string {
            let text = if uses.value || uses.compare {
                format!("(uint{bits}_t){}", literal.text)
            } else {
                literal.text
            };
            let comment = match literal.truncated {
                Some(length) => format!(" /* {address:#x}, truncated, {length} bytes */"),
                None => format!(" /* {address:#x} */"),
            };
            out.stats.strings += 1;
            out.compared |= uses.met;
            out.shown.insert(
                id,
                Shown {
                    text,
                    shape: Shape::String,
                    address,
                    comment,
                },
            );
            continue;
        }
        let hold = |mut shown: Shown| {
            if let Some(literal) = &held {
                shown.hold(literal);
            }
            shown
        };
        let Some((start, name)) = source.data_symbol(address) else {
            if function_starts
                && (super::address_constants::moves(function, id) || !uses.address && !uses.offset)
                && !(super::address_constants::stub_is_another(function, id)
                    && matches!(
                        callees.address_name(address),
                        Some(AddressName::ImportThunk(_))
                    ))
                && let Some(shown) =
                    function_name(callees, address, bits, uses.value || uses.offset, &reserved)
            {
                out.stats.names += 1;
                out.shown.insert(id, hold(shown));
            } else if let Some(hook) = hook
                && let Some(shown) = hook(id, address, bits, uses, &reserved)
            {
                match shown.shape {
                    Shape::String => out.stats.strings += 1,
                    Shape::Name => out.stats.names += 1,
                }
                out.hooked.insert(id);
                // The hook may have said it already.
                let bare = shown.comment.is_empty();
                (out.shown).insert(id, if bare { hold(shown) } else { shown });
            } else if let Some(literal) = &held {
                out.notes.insert(id, format!(" /* {} */", literal.text));
            }
            continue;
        };
        if !identifier(&name) || printer_name(&name) || reserved.contains(name.as_str()) {
            continue;
        }
        let offset = address - start;
        let pointer_only = !uses.value && !uses.offset && !uses.compare;
        let text = if offset > 0 {
            format!("((uint{bits}_t)&{name} + {offset:#x})")
        } else if pointer_only {
            format!("&{name}")
        } else {
            format!("(uint{bits}_t)&{name}")
        };
        out.stats.names += 1;
        out.shown.insert(
            id,
            hold(Shown {
                text,
                shape: Shape::Name,
                address,
                comment: format!(" /* {address:#x} */"),
            }),
        );
    }
    out.demote(function, |id| reached.contains(&id) || typed(id));
    out
}

/// A function start printed by name: its own name when a table gives one,
/// else `sub_<address>`; a start only discovery infers says so in its
/// comment. A value (stored, returned, joined) takes the integer cast C
/// needs for a function designator.
fn function_name(
    callees: &dyn CalleeSource,
    address: u64,
    bits: u16,
    value: bool,
    reserved: &HashSet<String>,
) -> Option<Shown> {
    let (name, inferred) = callees.function_start(address)?;
    let generated = format!("sub_{address:x}");
    let name = if identifier(&name) && !reserved.contains(name.as_str()) {
        name
    } else {
        generated.clone()
    };
    let text = if value {
        format!("(uint{bits}_t){name}")
    } else {
        name.clone()
    };
    let comment = match (inferred, name == generated) {
        (true, _) => " /* inferred function start */".to_owned(),
        (false, true) => String::new(),
        (false, false) => format!(" /* {address:#x} */"),
    };
    Some(Shown {
        text,
        shape: Shape::Name,
        address,
        comment,
    })
}

/// The address a value stands for when it is an integer constant that can
/// be one: 64 bits, or 32 bits (read as an address only after a zero
/// extension to 64), at least [`MIN_ADDRESS`].
fn candidate(function: &Function, id: ValueId) -> Option<u64> {
    let value = function.values.get(id as usize)?;
    let Op::Const(constant) = value.op else {
        return None;
    };
    if value.class != Class::Int
        || !matches!(value.bits, 32 | 64)
        || !super::address_constants::may_be_address(function, id)
    {
        return None;
    }
    let mask = if value.bits == 64 {
        u128::from(u64::MAX)
    } else {
        u128::from(u32::MAX)
    };
    let address = u64::try_from(constant.get() & mask).ok()?;
    (address >= MIN_ADDRESS).then_some(address)
}

/// Every reader of every value the blocks hold.
pub(super) fn users(function: &Function) -> HashMap<ValueId, Vec<User>> {
    let mut users: HashMap<ValueId, Vec<User>> = HashMap::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for &id in block.phis.iter().chain(&block.body) {
            function.value(id).op.for_each_operand(|operand| {
                users.entry(operand).or_default().push(User::Value(id))
            });
        }
        block.term.for_each_operand(|operand| {
            users
                .entry(operand)
                .or_default()
                .push(User::Terminator(index as u32))
        });
    }
    users
}

/// Whether the string at `address` is the only one of the image with its
/// characters: a literal of them is this object. Compilers keep identical
/// literals once in an image (MSVC's `/GF`, part of `/O1` and `/O2`, and the
/// sections GCC has the linker merge), and an array with the same characters
/// is another object, which this finds.
fn sole(source: &dyn LiteralSource, address: u64, layer: bool) -> bool {
    let window = if layer {
        source.layer_string_window(address, MAX_STRING_BYTES)
    } else {
        source.string_window(address, MAX_STRING_BYTES)
    };
    let Some(window) = window else {
        return false;
    };
    let Some(literal) = string_literal(&window, address) else {
        return false;
    };
    if literal.truncated.is_some() {
        return false;
    }
    let unit = if literal.text.starts_with('L') { 2 } else { 1 };
    window
        .bytes
        .chunks_exact(unit)
        .position(|character| character.iter().all(|&byte| byte == 0))
        .is_some_and(|characters| {
            // Of `"ab\0c"` the literal `"ab"` is another object too.
            let more = window.wide
                && !window.pure
                && followed_on(&window.bytes, (characters + 1) * unit, address);
            !more && source.only_string(address, characters * unit, unit)
        })
}

/// How the uses of the constant `id`, followed through phis, selects and
/// zero extensions, read it.
fn classify(function: &Function, users: &HashMap<ValueId, Vec<User>>, id: ValueId) -> Uses {
    let mut uses = Uses::default();
    let narrow = function.value(id).bits == 32;
    // An address of an image the loader moves is no number for any reader: an
    // operand it is not read through takes it as an integer, `(uint64_t)&x`.
    let moves = super::address_constants::moves(function, id);
    let integer = |uses: &mut Uses| {
        uses.identity = true;
        if moves {
            uses.value = true;
        } else {
            uses.other = true;
        }
    };
    // The function a call through a pointer reaches: `(*sub_1000)(1)`.
    let called = |uses: &mut Uses, direct: bool| match (moves, direct) {
        (true, true) => uses.argument = true,
        (true, false) => uses.value = true,
        (false, _) => uses.other = true,
    };
    // The object an access reaches. After a phi or select the constant itself
    // is given to a variable.
    let accessed = |uses: &mut Uses, direct: bool| {
        uses.address = true;
        uses.value |= moves && !direct;
    };
    // (value, widened to 64 bits, read straight from the constant)
    let mut stack = vec![(id, !narrow, true)];
    let mut visited = HashSet::new();
    let mut steps = 0;
    while let Some((current, wide, direct)) = stack.pop() {
        if !visited.insert((current, wide)) {
            continue;
        }
        for &user in users.get(&current).map_or(&[][..], Vec::as_slice) {
            steps += 1;
            if steps > MAX_FLOW_STEPS {
                integer(&mut uses);
                return uses;
            }
            match user {
                User::Value(reader) => {
                    let value = function.value(reader);
                    match &value.op {
                        Op::Phi { .. } if value.class == Class::Int => {
                            stack.push((reader, wide, false));
                        }
                        Op::Select { c, .. } if *c != current && value.class == Class::Int => {
                            stack.push((reader, wide, false));
                        }
                        Op::Ext { signed: false, .. } if !wide && value.bits == 64 => {
                            stack.push((reader, true, false));
                        }
                        _ if !wide => integer(&mut uses),
                        Op::Call(site) => {
                            if matches!(site.target, Target::Indirect { value } if value == current)
                            {
                                called(&mut uses, direct);
                            } else if direct {
                                uses.argument = true;
                            } else {
                                uses.value = true;
                            }
                        }
                        Op::Store { addr, v, .. } => {
                            if *addr == current {
                                accessed(&mut uses, direct);
                            }
                            if *v == current {
                                uses.value = true;
                                uses.met |= loaded_and_compared(function, users, *addr);
                            }
                        }
                        Op::Load { addr, .. } if *addr == current => {
                            accessed(&mut uses, direct);
                        }
                        Op::Cmp {
                            pred: Pred::Eq | Pred::Ne,
                            a,
                            b,
                        } => {
                            uses.compare = true;
                            let other = if *a == current { *b } else { *a };
                            uses.met |= !null(function, other);
                        }
                        Op::Bin(BinaryOp::Add, ..) => {
                            uses.offset = true;
                            uses.identity = true;
                            uses.indexed |= users.get(&reader).is_some_and(|users| {
                                users.iter().any(|user| {
                                    matches!(user, User::Value(user) if matches!(
                                        function.value(*user).op,
                                        Op::Load { addr, .. } | Op::Store { addr, .. }
                                            if addr == reader
                                    ))
                                })
                            });
                        }
                        Op::Bin(BinaryOp::Subtract, a, b) if *a == current && *b != current => {
                            uses.offset = true;
                            uses.identity = true;
                        }
                        // The distance to an address (`p - buffer`): only a
                        // proven one is known to be no number.
                        Op::Bin(BinaryOp::Subtract, _, b)
                            if *b == current && function.value(id).address & 1 == 1 =>
                        {
                            uses.value = true;
                            uses.identity = true;
                        }
                        // Two pointers put into one register, to be stored.
                        Op::Insert { v, .. } if moves && *v == current => uses.value = true,
                        Op::Ext { signed: false, .. } if moves && value.bits == 128 => {
                            uses.value = true;
                        }
                        _ => integer(&mut uses),
                    }
                }
                User::Terminator(block) => {
                    if !wide {
                        integer(&mut uses);
                        continue;
                    }
                    match &function.blocks[block as usize].term {
                        Terminator::Return { target, .. } if *target == Some(current) => {
                            uses.other = true;
                        }
                        Terminator::Return { .. } | Terminator::Unrecovered { .. } => {
                            uses.value = true;
                        }
                        Terminator::TailCall { site, values } => {
                            if matches!(site.target, Target::Indirect { value } if value == current)
                            {
                                called(&mut uses, direct);
                            }
                            if site.args.iter().any(|arg| arg.value == current) {
                                if direct {
                                    uses.argument = true;
                                } else {
                                    uses.value = true;
                                }
                            }
                            if values.iter().any(|&(_, value)| value == current) {
                                uses.value = true;
                            }
                        }
                        _ => integer(&mut uses),
                    }
                }
            }
            if uses.other {
                return uses;
            }
        }
    }
    uses
}

/// Whether a value is the constant zero.
fn null(function: &Function, id: ValueId) -> bool {
    matches!(function.value(id).op, Op::Const(constant) if constant.get() == 0)
}

/// Whether the function compares what it loads through `addr` with anything
/// but null: an address stored there meets another one.
fn loaded_and_compared(
    function: &Function,
    users: &HashMap<ValueId, Vec<User>>,
    addr: ValueId,
) -> bool {
    let readers = |id: ValueId| {
        (users.get(&id).into_iter().flatten()).filter_map(|user| match *user {
            User::Value(reader) => Some(reader),
            User::Terminator(_) => None,
        })
    };
    readers(addr)
        .filter(
            |&load| matches!(function.value(load).op, Op::Load { addr: from, .. } if from == addr),
        )
        .any(|load| {
            readers(load).any(|reader| {
                matches!(function.value(reader).op, Op::Cmp { a, b, .. }
                    if !null(function, if a == load { b } else { a }))
            })
        })
}

/// A decoded string literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Literal {
    /// The C literal, quotes and `L` prefix included.
    pub text: String,
    /// The whole string's length in bytes, without its terminator, when
    /// the literal shows only its first [`MAX_SHOWN_CHARS`] characters.
    pub truncated: Option<usize>,
}

/// The string that starts at `address`, from the bytes of its section.
///
/// In a section of strings only, any byte starts one and any bytes may be
/// in it. Elsewhere (ELF `.rodata`, PE `.rdata`, which hold other constants
/// too) the byte before must end a string or the section must start there,
/// and the string must read as text: at least two characters of valid
/// UTF-8 (or UTF-16 on PE), with no control character other than tab,
/// line feed and carriage return. The string must end within
/// [`MAX_STRING_BYTES`] bytes.
pub fn string_literal(window: &StringWindow, address: u64) -> Option<Literal> {
    let bytes = &window.bytes;
    let starts = window.pure || matches!(window.previous, None | Some(0));
    if window.wide && !window.pure && address.is_multiple_of(2) && bytes.get(1) == Some(&0) {
        if !starts || bytes.first() == Some(&0) {
            return None;
        }
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|&unit| unit != 0)
            .collect();
        if units.len() * 2 + 2 > bytes.len() {
            return None; // no terminator within the bytes read
        }
        let text: String = char::decode_utf16(units.iter().copied())
            .collect::<Result<_, _>>()
            .ok()?;
        if text.chars().count() < 2 || !text.chars().all(textual) {
            return None;
        }
        let (body, truncated) = escape_chars(text.chars(), true);
        return Some(Literal {
            text: format!("L\"{body}\""),
            truncated: truncated.then_some(units.len() * 2),
        });
    }
    if !starts {
        return None;
    }
    let end = bytes.iter().position(|&byte| byte == 0)?;
    let run = &bytes[..end];
    if !window.pure {
        let text = std::str::from_utf8(run).ok()?;
        if text.chars().count() < 2 || !text.chars().all(textual) {
            return None;
        }
    }
    let (body, truncated) = escape_bytes(run);
    Some(Literal {
        text: format!("\"{body}\""),
        truncated: truncated.then_some(run.len()),
    })
}

/// A character text holds: not a control character other than tab, line
/// feed and carriage return.
fn textual(c: char) -> bool {
    !c.is_control() || matches!(c, '\t' | '\n' | '\r')
}

/// The body of a C literal for `bytes`: valid UTF-8 as characters, any
/// other byte as `\x` (see [`Escaper`]). Whether it was cut.
fn escape_bytes(bytes: &[u8]) -> (String, bool) {
    let mut escaper = Escaper::default();
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if !escaper.char(c, false) {
                return (escaper.out, true);
            }
        }
        for &byte in chunk.invalid() {
            if !escaper.byte(byte) {
                return (escaper.out, true);
            }
        }
    }
    (escaper.out, false)
}

fn escape_chars(chars: impl Iterator<Item = char>, wide: bool) -> (String, bool) {
    let mut escaper = Escaper::default();
    for c in chars {
        if !escaper.char(c, wide) {
            return (escaper.out, true);
        }
    }
    (escaper.out, false)
}

/// Writes the body of a C string literal that only printable ASCII spells:
/// `"`, `\` and `?` (trigraphs) escaped, control characters as their C
/// escapes or `\x`, a `/` next to `*` or `/` as `\x2f` (so no tool that
/// strips comments without reading literals sees one), and every other
/// non-ASCII character as `\u` or `\U` (C1 controls, which C does not allow
/// as universal character names, as the `\x` escapes of their UTF-8
/// bytes). Bidirectional controls are therefore never printed as such. A
/// `\x` escape is followed by `""` when a hexadecimal digit comes next, so
/// the escape cannot run into it.
#[derive(Default)]
struct Escaper {
    out: String,
    chars: usize,
    /// The last thing written was a `\x` escape.
    hex: bool,
    /// The last character was `/` or `*`.
    previous: Option<char>,
    /// A `/` was written raw last and must be rewritten if a `*` or `/`
    /// follows: the position of that `/` in `out`.
    raw_slash: Option<usize>,
}

impl Escaper {
    /// Write one character; false when the shown length is reached.
    fn char(&mut self, c: char, wide: bool) -> bool {
        if self.chars >= MAX_SHOWN_CHARS {
            return false;
        }
        self.chars += 1;
        // A raw `/` before `*` or `/` is rewritten; the character after it
        // is no hexadecimal digit.
        let slash = self.raw_slash.take();
        if matches!(c, '*' | '/')
            && let Some(at) = slash
        {
            self.out.replace_range(at..at + 1, "\\x2f");
        }
        let previous = std::mem::replace(&mut self.previous, Some(c));
        let simple = match c {
            '"' => Some("\\\""),
            '\\' => Some("\\\\"),
            '?' => Some("\\?"),
            '\n' => Some("\\n"),
            '\t' => Some("\\t"),
            '\r' => Some("\\r"),
            '\u{7}' => Some("\\a"),
            '\u{8}' => Some("\\b"),
            '\u{c}' => Some("\\f"),
            '\u{b}' => Some("\\v"),
            _ => None,
        };
        if let Some(text) = simple {
            self.out.push_str(text);
            self.hex = false;
            return true;
        }
        if c == '/' && matches!(previous, Some('*' | '/')) {
            self.push_hex(0x2f);
            return true;
        }
        if c.is_ascii_graphic() || c == ' ' {
            if self.hex && c.is_ascii_hexdigit() {
                self.out.push_str("\"\"");
            }
            if c == '/' {
                self.raw_slash = Some(self.out.len());
            }
            self.out.push(c);
            self.hex = false;
            return true;
        }
        let code = u32::from(c);
        if code < 0x80 {
            self.push_hex(code as u8);
        } else if code < 0xa0 && !wide {
            let mut buffer = [0; 4];
            for &byte in c.encode_utf8(&mut buffer).as_bytes() {
                self.push_hex(byte);
            }
        } else if code < 0xa0 {
            // One wide unit: `\x` stands for its value.
            self.out.push_str(&format!("\\x{code:x}"));
            self.hex = true;
        } else if code <= 0xffff {
            self.out.push_str(&format!("\\u{code:04x}"));
            self.hex = false;
        } else {
            self.out.push_str(&format!("\\U{code:08x}"));
            self.hex = false;
        }
        true
    }

    /// Write one byte that is not valid UTF-8; false when the shown length
    /// is reached.
    fn byte(&mut self, byte: u8) -> bool {
        if self.chars >= MAX_SHOWN_CHARS {
            return false;
        }
        self.chars += 1;
        self.raw_slash = None;
        self.previous = None;
        self.push_hex(byte);
        true
    }

    fn push_hex(&mut self, byte: u8) {
        self.raw_slash = None;
        self.out.push_str(&format!("\\x{byte:02x}"));
        self.hex = true;
    }
}

/// Whether a name can be printed as it is: ASCII identifier characters, not
/// starting with a digit, at most [`MAX_NAME_BYTES`] bytes. Any other name
/// keeps the address.
pub(crate) fn identifier(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !name.starts_with(|c: char| c.is_ascii_digit())
}

/// Names the text already gives a meaning: C keywords and type names, the
/// function's register names, and the forms of its variables, parameters,
/// labels and unknown values.
fn reserved_names(function: &Function) -> HashSet<String> {
    const WORDS: &[&str] = &[
        "auto",
        "break",
        "case",
        "char",
        "const",
        "continue",
        "default",
        "do",
        "double",
        "else",
        "enum",
        "extern",
        "float",
        "for",
        "goto",
        "if",
        "inline",
        "int",
        "long",
        "register",
        "restrict",
        "return",
        "short",
        "signed",
        "sizeof",
        "static",
        "struct",
        "switch",
        "typedef",
        "union",
        "unsigned",
        "void",
        "volatile",
        "while",
        "bool",
        "true",
        "false",
        "flags_t",
        "uint8_t",
        "uint16_t",
        "uint32_t",
        "uint64_t",
        "uint128_t",
        "int8_t",
        "int16_t",
        "int32_t",
        "int64_t",
        "uintptr_t",
        "intptr_t",
        "size_t",
        "NULL",
        "memory",
    ];
    let mut names: HashSet<String> = WORDS.iter().map(|&word| word.to_owned()).collect();
    for var in 0..function.vars.len() {
        names.insert(function.var_name(var as u16));
    }
    names
}

/// Whether the printer gives a name spelled like `name` to something of its
/// own: a [`generated_name`], a slot of the frame or the frame, a type or an
/// intrinsic. An object of the program called so prints as its address.
pub(crate) fn printer_name(name: &str) -> bool {
    generated_name(name)
        || slot_name(name)
        || name == "frame"
        || name.starts_with("_mm_")
        || name.ends_with("_t")
}

/// Whether `name` is that of a slot of the frame: `local_28`, or `local_p8`
/// above the return address.
pub(crate) fn slot_name(name: &str) -> bool {
    let hex = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    name.strip_prefix("local_")
        .map(|rest| rest.strip_prefix('p').unwrap_or(rest))
        .is_some_and(|rest| rest.split('_').all(hex))
}

/// Whether a name is one of the generated forms (`v12`, `sub_401000`,
/// `stack_28`, `L_401000`, `unknown_...`, `undefined_...`).
pub(crate) fn generated_name(name: &str) -> bool {
    let hex_after = |prefix: &str| {
        name.strip_prefix(prefix).is_some_and(|rest| {
            !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    };
    name.strip_prefix('v')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()))
        || hex_after("sub_")
        || hex_after("stack_")
        || hex_after("L_")
        || name.starts_with("unknown_")
        || name.starts_with("undefined_")
}

#[cfg(test)]
#[path = "literals_tests.rs"]
mod tests;
