//! A variable that holds the flags of a comparison for one test is the
//! `bool` of that test (the `--readable` view, [`super::guesses`]).
//!
//! Where a jump tests the flags of one of several instructions, as at the
//! head of a loop whose test also stands at its end, the text keeps the flags:
//!
//! ```c
//! flags_t v6;                                       bool v6;
//! v6 = __flags_x86_subtract_subtract32(a, b);       v6 = a < b;
//! while (__x86_cond_b(v6)) {                        while (v6) {
//!     ..                                                ..
//!     v6 = __flags_x86_subtract_subtract32(c, d);       v6 = c < d;
//! }                                                 }
//! ```
//!
//! Every value the variable is given must be the flags of a subtraction or an
//! AND, and every reader the same condition or its opposite. What that
//! condition says of such flags is the table's ([`x86_recipe`]), for the
//! instruction that made them: `js` reads the sign of `a - b` after a
//! subtraction, and of `a & b` after an AND. The operands are read where they
//! were read.

use crate::ir::FlagRule;

use super::conditions::{Form, x86_recipe};
use super::guesses::{arguments, closing, code_ranges, declaration, ident_byte, identifier_places};
use super::hir::{Pred, X86Cc};
use super::jump_tests::{converted, whole};
use super::tail_copies::{declared, numbered};

const FLAGS: &str = "flags_t ";
const TEST: &str = "__x86_cond_";
const VALUE: &str = " = __flags_x86_";

/// Where a line has the variable.
enum Place {
    /// `flags_t v1, v2;`
    Declared,
    /// `v1 = __flags_..(a, b);`: the rule, the width and the operands, and
    /// whether it declares the variable.
    Given {
        rule: FlagRule,
        bits: u32,
        operands: [String; 2],
        end: usize,
        declares: bool,
    },
    /// `__x86_cond_b(v1)`, where it starts and whether a `!` stands before it.
    Tested {
        code: X86Cc,
        start: usize,
        not: bool,
    },
}

pub(super) fn apply(lines: &mut Vec<String>) {
    if !lines.iter().any(|line| line.contains(VALUE)) {
        return;
    }
    let Some(from) = declaration(lines) else {
        return;
    };
    let names: Vec<String> = (lines[from + 1..].iter())
        .filter(|line| line.trim_start().starts_with(FLAGS))
        .flat_map(|line| declared(line))
        .filter(|name| numbered(name))
        .collect();
    for name in &names {
        let _ = as_bool(lines, from + 1, name);
    }
}

fn as_bool(lines: &mut Vec<String>, from: usize, name: &str) -> Option<()> {
    let mut places = Vec::new();
    for (index, line) in lines.iter().enumerate().skip(from) {
        let ranges = code_ranges(line);
        for at in identifier_places(line, name, &ranges) {
            places.push((index, at, place(line, name, at)?));
        }
    }
    let codes: Vec<(X86Cc, bool)> = (places.iter())
        .filter_map(|(_, _, place)| match place {
            Place::Tested { code, not, .. } => Some((*code, *not)),
            _ => None,
        })
        .collect();
    let first = codes.first()?.0;
    let other = opposite(first)?;
    if !(codes.iter()).all(|(code, _)| [first, other].contains(code)) {
        return None;
    }
    // (Not `v1 = __flags_..(__x86_cond_b(v1) ? a : b, c);`.)
    let inside = |line: usize, at: usize| {
        (places.iter()).any(|(index, other, place)| {
            *index == line && *other > at && matches!(place, Place::Tested { .. })
        })
    };
    if (places.iter())
        .any(|(index, at, place)| matches!(place, Place::Given { .. }) && inside(*index, *at))
    {
        return None;
    }
    // With as few `!` as can be.
    let negated = |base: X86Cc| {
        let holds = |&&(code, not): &&(X86Cc, bool)| (code == base) == not;
        codes.iter().filter(holds).count()
    };
    let base = match negated(first) <= negated(other) {
        true => first,
        false => other,
    };
    let kinds: Vec<(String, String)> = kinds(&lines[from..]);
    let mut changed: Vec<(usize, String)> = Vec::new();
    let mut apart = None;
    // From the last, so that the places before keep theirs.
    for (index, at, place) in places.iter().rev() {
        let line = match changed.last() {
            Some((last, line)) if last == index => line.clone(),
            _ => lines[*index].clone(),
        };
        let line = match place {
            Place::Declared => {
                let names = declared(&line);
                let indent = &line[..line.len() - line.trim_start().len()];
                let own = format!("{indent}bool {name};");
                if names.len() == 1 {
                    own
                } else {
                    apart = Some((*index + 1, own));
                    let left: Vec<String> =
                        names.into_iter().filter(|other| other != name).collect();
                    format!("{indent}{FLAGS}{};", left.join(", "))
                }
            }
            Place::Given {
                rule,
                bits,
                operands,
                end,
                declares,
            } => {
                let value = compared(*rule, base, *bits, operands, &kinds)?;
                let start = if *declares { at - FLAGS.len() } else { *at };
                let kind = if *declares { "bool " } else { "" };
                format!("{}{kind}{name} = {value}{}", &line[..start], &line[*end..])
            }
            Place::Tested { code, start, not } => {
                let start = start - usize::from(*not);
                let sign = if (*code == base) == *not { "!" } else { "" };
                let end = at + name.len() + 1;
                format!("{}{sign}{name}{}", &line[..start], &line[end..])
            }
        };
        match changed.last_mut() {
            Some((last, text)) if last == index => *text = line,
            _ => changed.push((*index, line)),
        }
    }
    for (index, line) in changed {
        lines[index] = line;
    }
    if let Some((index, line)) = apart {
        lines.insert(index, line);
    }
    Some(())
}

/// What `line` does with the variable at `at`. None for all else.
fn place(line: &str, name: &str, at: usize) -> Option<Place> {
    let (before, after) = (&line[..at], &line[at + name.len()..]);
    if let Some(head) = before.strip_suffix('(')
        && after.starts_with(')')
    {
        let start = head.rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        let start = start.map_or(0, |at| at + 1);
        return Some(Place::Tested {
            code: X86Cc::parse(head[start..].strip_prefix(TEST)?)?,
            start,
            not: line[..start].ends_with('!'),
        });
    }
    let list = line.trim_start().strip_prefix(FLAGS);
    if let Some(list) = list
        && let Some(names) = list.strip_suffix(';')
        && names.split(", ").all(numbered)
    {
        return Some(Place::Declared);
    }
    // A statement of its own, or that of an `if` on its line.
    let declares = before.trim_start() == FLAGS;
    let alone = before.trim_start().is_empty()
        || before.trim_start().starts_with("if (") && before.ends_with(") ");
    if !declares && !alone {
        return None;
    }
    let kind = after.strip_prefix(VALUE)?;
    let open = at + name.len() + VALUE.len() + kind.find('(')?;
    let kind = &kind[..kind.find('(')?];
    let (rule, bits) = match kind.strip_prefix("subtract_subtract") {
        Some(bits) => (FlagRule::X86Subtract, bits),
        None => (FlagRule::X86Logic, kind.strip_prefix("logic_and")?),
    };
    let bits = (bits.parse().ok()).filter(|bits| [8, 16, 32, 64].contains(bits))?;
    let ranges = code_ranges(line);
    let end = closing(line, open, &ranges)?;
    if !line[end + 1..].starts_with(';') {
        return None;
    }
    let [one, other] = arguments(line, open, end, &ranges)[..] else {
        return None;
    };
    Some(Place::Given {
        rule,
        bits,
        operands: [one.to_owned(), other.to_owned()],
        end: end + 1,
        declares,
    })
}

fn opposite(code: X86Cc) -> Option<X86Cc> {
    use X86Cc::{A, Ae, B, Be, E, G, Ge, L, Le, Ne, Ns, S};
    Some(match code {
        E => Ne,
        Ne => E,
        B => Ae,
        Ae => B,
        Be => A,
        A => Be,
        L => Ge,
        Ge => L,
        Le => G,
        G => Le,
        S => Ns,
        Ns => S,
        _ => return None,
    })
}

/// The variables declared once in `lines`, each with its type.
fn kinds(lines: &[String]) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for line in lines {
        for name in declared(line) {
            let text = line.trim_start();
            let kind = text.split(' ').next().unwrap_or_default().to_owned();
            // (`T *v1, v2` says two types, and an array has another.)
            let what = text.split(" = ").next().unwrap_or_default();
            let kind = if what.contains(['*', '[']) {
                String::new()
            } else {
                kind
            };
            found.push((name, kind));
        }
    }
    let once = |name: &String| found.iter().filter(|(other, _)| other == name).count() == 1;
    (found.iter())
        .filter(|(name, _)| once(name))
        .cloned()
        .collect()
}

/// What the condition `code` says of the flags `rule` leaves for two operands
/// of `bits` bits. None where that is no comparison: `jo`, `jp`, and `jb`
/// after an AND.
fn compared(
    rule: FlagRule,
    code: X86Cc,
    bits: u32,
    [one, other]: &[String; 2],
    kinds: &[(String, String)],
) -> Option<String> {
    let sign = |pred: Pred| match pred {
        Pred::Eq => ("==", false),
        Pred::Ne => ("!=", false),
        Pred::Ult => ("<", false),
        Pred::Ule => ("<=", false),
        Pred::Ugt => (">", false),
        Pred::Uge => (">=", false),
        Pred::Slt => ("<", true),
        Pred::Sle => ("<=", true),
        Pred::Sgt => (">", true),
        Pred::Sge => (">=", true),
    };
    let operand = |text: &str, signed: bool| {
        let kind = format!("{}int{bits}_t", if signed { "" } else { "u" });
        let known = kinds.iter().any(|(name, own)| name == text && *own == kind);
        let read =
            (text.strip_prefix(&format!("*({kind}*)"))).is_some_and(|of| whole(of).is_some());
        // (`0xffffffff` is a number of 32 bits without a sign.)
        let counts = bits - u32::from(signed);
        let fits = literal(text).is_some_and(|value| counts == 64 || value >> counts == 0)
            // (`7u` makes a comparison one without a sign.)
            && !(signed && text.ends_with('u'));
        match known || read || fits {
            true => text.to_owned(),
            false => converted(&kind, text),
        }
    };
    match x86_recipe(rule, code)? {
        Form::Compare(pred) => {
            let (sign, signed) = sign(pred);
            // (Two literals would be compared as `int`, which holds them.)
            Some(format!(
                "{} {sign} {}",
                operand(one, signed),
                operand(other, signed)
            ))
        }
        // The sign of `a - b`, which wraps: not that of `a < b`.
        Form::ResultZero(pred) if rule == FlagRule::X86Subtract => {
            let (sign, _) = sign(pred);
            // (Of two literals C would take the difference as an `int`.)
            let one = match literal(one) {
                Some(_) => converted(&format!("uint{bits}_t"), one),
                None => operand(one, false),
            };
            let other = operand(other, false);
            Some(format!("(int{bits}_t)({one} - {other}) {sign} 0"))
        }
        Form::ResultZero(pred) if rule == FlagRule::X86Logic => {
            let (sign, signed) = sign(pred);
            if one == other && one.bytes().all(ident_byte) {
                return Some(format!("{} {sign} 0", operand(one, signed)));
            }
            let both = format!("{} & {}", operand(one, false), operand(other, false));
            Some(match signed {
                true => format!("(int{bits}_t)({both}) {sign} 0"),
                false => format!("({both}) {sign} 0"),
            })
        }
        _ => None,
    }
}

/// The value of a literal without a sign or a suffix but `u`.
fn literal(text: &str) -> Option<u64> {
    let text = text.strip_suffix('u').unwrap_or(text);
    match text.strip_prefix("0x") {
        Some(digits) => u64::from_str_radix(digits, 16).ok(),
        None => text.parse().ok(),
    }
}

#[cfg(test)]
#[path = "flag_values_tests.rs"]
mod tests;
