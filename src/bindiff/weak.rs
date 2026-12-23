//! Pairs that no name supports: both builds name the function, and the
//! names are of two functions.
//!
//! Code or structure alone made such a pair. It may be a function that was
//! renamed, or two functions, one gone and one new, that look alike or are
//! called from the same place. Nothing in the files tells which, so the pair
//! stays and the lists of added and removed functions name its two sides
//! too, marked with what they are paired with (`weak_match`). So it is with
//! a function one build exports and the other, which exports others, has no
//! name for.

use std::collections::HashSet;

use crate::function_index::FunctionIndex;

use super::matcher::{Pair, observed_name};

/// Whether both builds name the functions of `pair` and the names are of two
/// functions. `false` where a build has no name for its own: nothing then
/// speaks against the pair.
pub(super) fn is_weak(pair: &Pair, old: &FunctionIndex, new: &FunctionIndex) -> bool {
    let names = (
        observed_name(old, pair.old as usize),
        observed_name(new, pair.new as usize),
    );
    match names {
        (Some(left), Some(right)) => !same_function(left, right),
        _ => false,
    }
}

/// Whether one build exports the function of `pair` under a name that the
/// other build has nowhere, and that one has no name for its own: a function
/// that is new there, or one that was not exported. `exported` are the
/// addresses each build exports.
pub(super) fn is_export_of_one(
    pair: &Pair,
    sides: [&FunctionIndex; 2],
    exported: [&HashSet<u64>; 2],
    names: [&HashSet<&str>; 2],
) -> bool {
    let ordinals = [pair.old as usize, pair.new as usize];
    let own = [0, 1].map(|side| observed_name(sides[side], ordinals[side]));
    let (side, name) = match own {
        [Some(name), None] => (0, name),
        [None, Some(name)] => (1, name),
        _ => return false,
    };
    let address = sides[side].function(ordinals[side]).address;
    // A build that exports nothing says nothing of what it lacks.
    exported[side].contains(&address)
        && !exported[1 - side].is_empty()
        && !names[1 - side].contains(name)
}

/// Whether a build has a name for one function of `pair` alone.
pub(super) fn is_named_once(pair: &Pair, old: &FunctionIndex, new: &FunctionIndex) -> bool {
    observed_name(old, pair.old as usize).is_some()
        != observed_name(new, pair.new as usize).is_some()
}

/// Whether two symbols may be of one function: the same name but for what a
/// compiler adds to that of a copy or a part it makes (`.part.0`,
/// `.isra.0`), or for the parameters (a function whose parameters changed
/// has another symbol).
fn same_function(left: &str, right: &str) -> bool {
    let (left, right) = (whole(left), whole(right));
    if left == right {
        return true;
    }
    let name = |symbol: &str| {
        let text = crate::demangle_display::demangle(symbol)?;
        without_parameters(&text).map(str::to_owned)
    };
    matches!((name(left), name(right)), (Some(left), Some(right)) if left == right)
}

/// A symbol without what a compiler adds behind a dot.
pub(super) fn whole(symbol: &str) -> &str {
    match symbol.find('.') {
        Some(at) if at > 0 => &symbol[..at],
        _ => symbol,
    }
}

/// The name in a demangled function: the text before its last list of
/// parameters. `None` for text that ends in none.
fn without_parameters(text: &str) -> Option<&str> {
    const BEHIND: [&str; 5] = [" const", " volatile", " &&", " &", " noexcept"];
    let mut text = text;
    while let Some(rest) = BEHIND.iter().find_map(|word| text.strip_suffix(word)) {
        text = rest;
    }
    text.ends_with(')').then_some(())?;
    let mut depth = 0_usize;
    for (at, byte) in text.bytes().enumerate().rev() {
        match byte {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[..at]).filter(|name| !name.is_empty());
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_names_of_one_function() {
        for (left, right) in [
            // `f(int)` against its part and a copy of it.
            ("_Z1fi", "_Z1fi.part.0"),
            ("_Z1fi.isra.0", "_Z1fi.constprop.0"),
            // `A::init(char const*)` against `A::init(B*, char const*)`.
            ("_ZN1A4initEPKc", "_ZN1A4initEP1BPKc"),
            // `A::get() const` against `A::get(int) const`.
            ("_ZNK1A3getEv", "_ZNK1A3getEi"),
            // `A::operator()(int)` against `A::operator()(long)`.
            ("_ZN1AclEi", "_ZN1AclEl"),
            ("?init@A@@QEAAXPEBD@Z", "?init@A@@QEAAXH@Z"),
            ("plain", "plain"),
        ] {
            assert!(same_function(left, right), "{left} {right}");
        }
    }

    #[test]
    fn names_of_two_functions() {
        for (left, right) in [
            // `A::first(char const*)` against `A::second(char const*)`.
            ("_ZN1A5firstEPKc", "_ZN1A6secondEPKc"),
            // The same member of another class, and of another instance.
            ("_ZN1A5firstEPKc", "_ZN1B5firstEPKc"),
            ("_ZN3BoxI1AE4growEi", "_ZN3BoxI1BE4growEi"),
            // The function type in the argument ends in parentheses too.
            ("_ZN3BoxIFviEE4growEi", "_ZN3BoxIFvlEE4growEi"),
            ("plain", "other"),
            ("plain", "_ZN1A5firstEPKc"),
        ] {
            assert!(!same_function(left, right), "{left} {right}");
        }
    }
}
