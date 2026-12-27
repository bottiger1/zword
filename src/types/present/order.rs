//! The arguments of System V calls in the order their prototype declares.
//!
//! Integers and floating-point numbers are passed in registers of their own,
//! so the code does not say how they are mixed: the stored text lists the
//! integers, then what is on the stack, then the numbers. A prototype says
//! it: `scale(m, 3, /*float*/ x)` of `scale(struct m *, float, int)` is
//! `scale(m, /*float*/ x, 3)`.

use std::collections::HashSet;

use super::calls::numeric;
use super::references::shown;
use super::{Context, LineEdit, Signature, SourceLine, call_arguments, called, own_header};
use crate::types::operand;

/// What a text whose calls list arguments as their prototypes do says of it.
pub(super) struct Order {
    /// The calls it holds for: all with a known prototype, or those of the
    /// functions it names.
    pub(super) clause: String,
    /// No call lists floating-point arguments behind the others because
    /// their positions are not known.
    pub(super) known: bool,
}

const DECLARED_ORDER: &str =
    "a call with a known prototype lists its arguments as the prototype does";

/// The arguments of `text` that are floating-point numbers ([`numeric`]).
fn numerics(text: &str) -> usize {
    text.char_indices()
        .filter(|&(at, c)| {
            c == '(' && numeric(&text[at + 1..]) || c == ',' && numeric(&text[at + 1..])
        })
        .count()
}

/// The name of what is called by the parenthesis at `open`.
fn callee_name(text: &str, open: usize) -> &str {
    let from = text[..open]
        .rfind(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '~' | ':')))
        .map_or(0, |at| at + 1);
    &text[from..open]
}

/// Whether `argument` is a `?`: what is passed is not known.
fn missing(argument: &str) -> bool {
    operand::code(argument).is_none_or(|code| code.trim() == "?" || code.trim().is_empty())
}

impl Context<'_> {
    /// Whether the call of `signature` whose text has `arguments` has just
    /// those the prototype declares, each in its place. Not where one is
    /// missing or left over, where one is passed as something whose
    /// registers are not known here, or where a number may stand for an
    /// integer or an integer for a number.
    pub(super) fn as_declared(&self, signature: &Signature, arguments: &[&str]) -> bool {
        if arguments.iter().any(|argument| missing(argument)) {
            return false;
        }
        let Ok(hidden) = self.hidden_return(signature) else {
            return false;
        };
        let count = signature.params.len() + usize::from(hidden.is_some());
        let whole = match signature.variadic {
            true => arguments.len() >= count,
            false => arguments.len() == count,
        };
        if self.abi.name == "win64" || !whole {
            return whole && self.abi.name == "win64";
        }
        if self.abi.name != "sysv-x86_64" {
            return false;
        }
        let kinds = arguments[count - signature.params.len()..].iter();
        let kinds = kinds.map(|argument| numeric(argument));
        if signature.variadic {
            // What follows the named ones is of no known type.
            return (kinds.into_iter()).all(|number| !number)
                && (signature.params.iter()).all(|(_, ty)| self.in_integers(ty));
        }
        let mixed = self.lists_otherwise(signature);
        (signature.params.iter().zip(kinds)).all(|((_, ty), number)| {
            // The number says no more where all of them come last.
            let float = self.scalar(ty).is_some();
            (float || self.in_integers(ty)) && (number == float || float && !mixed)
        })
    }

    /// Where the text has each argument of a call of `signature`, in the
    /// order they are declared in, where the text lists `arguments` as the
    /// registers are.
    fn declared_order(&self, signature: &Signature, arguments: &[&str]) -> Option<Vec<usize>> {
        if arguments.iter().any(|argument| missing(argument)) {
            return None;
        }
        let mut order: Vec<usize> = (self.hidden_return(signature).ok()?.iter())
            .map(|_| 0)
            .collect();
        let hidden = order.len();
        for index in 0..signature.params.len() {
            order.push(self.listed_position(signature, index)?);
        }
        (arguments.len() == order.len()
            && (signature.params.iter().zip(&order[hidden..]))
                .all(|((_, ty), &at)| numeric(arguments[at]) == self.scalar(ty).is_some()))
        .then_some(order)
    }

    /// Whether the arguments of a call of `signature` are listed otherwise
    /// than it declares them.
    pub(super) fn lists_otherwise(&self, signature: &Signature) -> bool {
        self.abi.name == "sysv-x86_64" && !signature.variadic && {
            let positions =
                (0..signature.params.len()).map(|index| self.listed_position(signature, index));
            let positions: Option<Vec<usize>> = positions.collect();
            positions.is_some_and(|positions| !positions.is_sorted())
        }
    }

    /// Lists the arguments of the calls of `lines` as their prototypes do.
    /// What that says of the text, where any were listed otherwise. A call
    /// of one of several functions of a name stays as it is where its line
    /// is one of `undecided`, or for None: C++ might take another function
    /// for the arguments in their order, and no conversion is written.
    pub(super) fn order_arguments(
        &self,
        lines: &[SourceLine],
        edits: &mut [Vec<LineEdit>],
        undecided: Option<HashSet<String>>,
    ) -> Option<Order> {
        if self.abi.name != "sysv-x86_64" {
            return None;
        }
        let before = edits.to_vec();
        // What is said of the calls of a name holds for all of them, or none
        // is written anew.
        let mut left = HashSet::new();
        loop {
            match self.order_but(lines, edits, undecided.as_ref(), &left) {
                Ok(order) => return order,
                Err(more) => {
                    left.extend(more);
                    edits.clone_from_slice(&before);
                }
            }
        }
    }

    /// [`Self::order_arguments`] but for the calls of the functions of the
    /// names `left`. The names a call of which has another order than one
    /// written here come as an error.
    fn order_but(
        &self,
        lines: &[SourceLine],
        edits: &mut [Vec<LineEdit>],
        undecided: Option<&HashSet<String>>,
        left: &HashSet<String>,
    ) -> Result<Option<Order>, HashSet<String>> {
        let mut names: Vec<String> = Vec::new();
        let mut otherwise: HashSet<String> = HashSet::new();
        // Whether every call of a known prototype has that order, and the
        // floating-point arguments of those that have and of all.
        let (mut all, mut placed, mut count) = (true, 0, 0);
        for (line, edits) in lines.iter().zip(edits) {
            if own_header(line, self.entry) || line.text.starts_with("//") {
                continue;
            }
            let now = shown(line, edits);
            let open_choice = undecided.is_none_or(|lines| lines.contains(&line.text));
            let mut calls: Vec<(usize, Signature, bool)> = Vec::new();
            for token in &line.tokens {
                if let Some(callee) = called(token)
                    && let Some(from) = now.start(token.start as usize, line, edits)
                    && let Some(open) = now.text[from..].find('(')
                    && let Some(signature) = self.callee_signature(callee)
                {
                    let kept = self.folded(callee)
                        || open_choice
                            && (self.overloads(callee, &signature))
                                .is_none_or(|others| !others.is_empty());
                    calls.push((from + open, signature, kept));
                }
            }
            let entries = self.overloaded_entries.get(&line.text);
            for (open, entry) in entries.into_iter().flatten() {
                if let Some(entry) = entry
                    && let Some(at) = entry.shown_at(&now, *open, line, edits)
                {
                    let kept = open_choice
                        && entry
                            .others
                            .as_ref()
                            .is_none_or(|others| !others.is_empty());
                    calls.push((at, entry.signature.clone(), kept));
                } else {
                    all = false;
                }
            }
            // The last first: a call in an argument moves with it, and the
            // text before it stays where it is.
            calls.sort_by_key(|(open, ..)| std::cmp::Reverse(*open));
            calls.dedup_by_key(|(open, ..)| *open);
            let mut text = now.text.clone();
            for (open, signature, kept) in calls {
                let arguments = |text: &str| {
                    let spans = call_arguments(text, open).unwrap_or_default();
                    let all = spans.iter().map(|&(from, to)| text[from..to].to_owned());
                    all.collect::<Vec<String>>()
                };
                let name = callee_name(&text, open).to_owned();
                let last = name.rsplit("::").next().unwrap_or_default().to_owned();
                if !kept
                    && !left.contains(&last)
                    && let Some(new) = self.ordered(&text, open, &signature)
                {
                    text = new;
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                let now = arguments(&text);
                let now: Vec<&str> = now.iter().map(String::as_str).collect();
                match self.as_declared(&signature, &now) {
                    true => placed += now.iter().filter(|argument| numeric(argument)).count(),
                    false => {
                        all = false;
                        otherwise.insert(last);
                    }
                }
            }
            count += numerics(&text);
            if text != now.text {
                for (from, to, new) in super::signed::changes(&now.text, &text).into_iter().rev() {
                    now.respell(line, edits, (from, to), &new);
                }
                edits.sort_by_key(|edit| (edit.start, edit.end));
            }
        }
        if names.is_empty() {
            return Ok(None);
        }
        // Numbers behind the others in a call that is not known here.
        all &= placed >= count;
        otherwise.retain(|last| {
            (names.iter()).any(|name| name.rsplit("::").next() == Some(last.as_str()))
        });
        if !all && !otherwise.is_empty() {
            return Err(otherwise);
        }
        let clause = match all {
            true => DECLARED_ORDER.to_owned(),
            false => format!(
                "the calls of {} list their arguments as the prototype does",
                names.join(", ")
            ),
        };
        Ok(Some(Order {
            clause,
            known: placed >= count,
        }))
    }

    /// `text` with the arguments of the call that opens at `open` in the
    /// order of `signature`, where that is another.
    fn ordered(&self, text: &str, open: usize, signature: &Signature) -> Option<String> {
        if !self.lists_otherwise(signature) {
            return None;
        }
        let spans: Vec<(usize, usize)> = call_arguments(text, open)?
            .into_iter()
            .map(|(from, to)| {
                let part = &text[from..to];
                let start = from + part.len() - part.trim_start().len();
                (start, from + part.trim_end().len())
            })
            .collect();
        let arguments: Vec<&str> = spans.iter().map(|&(from, to)| &text[from..to]).collect();
        let order = self.declared_order(signature, &arguments)?;
        let mut new = text[..spans.first()?.0].to_owned();
        for (index, &at) in order.iter().enumerate() {
            new.push_str(arguments[at]);
            let end = spans[index].1;
            let next = spans.get(index + 1).map_or(text.len(), |next| next.0);
            new.push_str(&text[end..next]);
        }
        Some(new)
    }
}
