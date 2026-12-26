//! A recovered `switch` as it was written (the readable view).
//!
//! A compiler tests that a value is one of a table's rows and jumps through
//! the table. Where the text keeps both,
//!
//! ```c
//! uint32_t v1 = f() - 0x16;
//! if (v1 > 2) return 1;
//! v2 = *(uint8_t*)(v1 + table);
//! switch (v1) { case 0: return 0; case 1 ... 2: return 1; }
//! ```
//!
//! this view prints the `switch` they were compiled from:
//!
//! ```c
//! uint32_t v1 = f();
//! switch (v1) { case 0x16: return 0; default: return 1; }
//! ```
//!
//! * [`join_guards`]: the test admits `0 ..= H` of an unsigned variable and
//!   the cases list each of these values once, so the other arm of the test
//!   is the `default`. What stands between the test and the `switch` would
//!   then run for every value: it must be a value nothing reads, and goes.
//! * [`source_labels`]: `v1 = x - c;` that only the `switch` and tests of its
//!   bounds read is `x`, a label `n` is `n + c`, and a test `v1 > 8` is
//!   `v1 - c > 8`. All wrap at the width of `v1`, so no two labels become
//!   one; a range that would wrap keeps the labels as they are. The same of
//!   `switch (x - c)`, where no label leaves an `int`.
//! * [`bare_selectors`]: `switch ((uint64_t)(int32_t)v1)` of a variable of 32
//!   bits is `switch (v1)`, where no label leaves an `int`: a number that is
//!   negative or above is none of the labels, extended or not.
//!
//! No guess: the text computes the same.

use super::guesses::ident_byte;
use super::text_flow::Flow;
use super::unread_text::{
    address_taken, computes, jump_target, loads, mentions, parameters, places, unread_value,
    uses_of, with_marks,
};

/// Lines looked at between a test and its `switch`.
const MAX_BETWEEN: usize = 3;
/// Lines of the arm that becomes the `default`.
const MAX_DEFAULT: usize = 8;
/// Values the cases of a `switch` list.
const MAX_VALUES: u64 = 4096;
const STEP: usize = 4;

/// One `case ...:` or `default:` line and the lines up to the next.
struct Group {
    /// The values, as first and last of each range; `None` for `default:`.
    labels: Option<Vec<(u64, u64)>>,
    /// Its line, and the line after its last.
    at: usize,
    end: usize,
}

/// A `switch` on a variable.
struct Switch {
    selector: String,
    indent: usize,
    head: usize,
    /// The line of its `}`.
    close: usize,
    groups: Vec<Group>,
}

/// Both on the function `lines` declares.
pub(super) fn as_written(lines: &mut Vec<String>) {
    if !lines.iter().any(|line| line.contains("switch (")) {
        return;
    }
    with_marks(lines, |lines| {
        let Some(at) = super::guesses::declaration(lines) else {
            return;
        };
        let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
            return;
        };
        let mut body = lines[at + 1..at + 1 + end].to_vec();
        let own = parameters(&lines[at]);
        let joined = join_guards(&mut body, &own);
        let moved = source_labels(&mut body, &own);
        if joined || moved {
            lines.splice(at + 1..at + 1 + end, body);
        }
    });
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn number(text: &str) -> Option<u64> {
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| text.parse().ok())?,
    }
}

/// The note on a label of a moved `switch`, which names the constant `value`
/// of an enum the label stands for before the move ([`source_labels`]):
/// ` /* RED = 5 */`.
pub(crate) fn label_note(name: &str, value: u64) -> String {
    format!(" /* {name} = {} */", literal(value))
}

/// The names the notes of a line of labels give values ([`label_note`]).
fn noted(line: &str) -> Vec<(u64, &str)> {
    line.split(" /* ")
        .skip(1)
        .filter_map(|rest| rest.split_once(" */")?.0.rsplit_once(" = "))
        .filter_map(|(name, value)| Some((number(value)?, name)))
        .collect()
}

/// `line` without the notes on its labels.
fn unnoted(line: &str) -> String {
    let mut parts = line.split(" /* ");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push_str(part.split_once(" */").map_or(part, |(_, rest)| rest));
    }
    out
}

/// `case 1: case 3 ... 5:` as ranges.
fn labels(line: &str) -> Option<Vec<(u64, u64)>> {
    unnoted(line)
        .trim()
        .strip_suffix(':')?
        .split(": ")
        .map(|label| {
            let label = label.strip_prefix("case ")?;
            match label.split_once(" ... ") {
                Some((first, last)) => Some((number(first)?, number(last)?)),
                None => number(label).map(|value| (value, value)),
            }
        })
        .collect::<Option<Vec<_>>>()
        .filter(|ranges| ranges.iter().all(|(first, last)| first <= last))
}

/// How the text spells a constant.
fn literal(value: u64) -> String {
    super::emit_text::literal(u128::from(value))
}

/// The `switch` that starts at line `head`, where its labels are numbers.
fn switch_at(body: &[String], head: usize) -> Option<Switch> {
    let line = body.get(head)?;
    let selector = line.trim().strip_prefix("switch (")?.strip_suffix(") {")?;
    let own = indent(line);
    let mut groups: Vec<Group> = Vec::new();
    for (at, line) in body.iter().enumerate().skip(head + 1) {
        if line.trim().is_empty() {
            return None;
        }
        let deep = indent(line);
        if deep > own {
            groups.last()?;
            continue;
        }
        if deep < own {
            return None;
        }
        let text = line.trim();
        // The label of a `goto` in the arm of a case.
        if text
            .strip_suffix(':')
            .is_some_and(|label| label.starts_with("L_") && label.bytes().all(ident_byte))
        {
            groups.last()?;
            continue;
        }
        if text == "}" {
            if let Some(group) = groups.last_mut() {
                group.end = at;
            }
            return Some(Switch {
                selector: selector.to_owned(),
                indent: own,
                head,
                close: at,
                groups,
            });
        }
        if let Some(group) = groups.last_mut() {
            group.end = at;
        }
        groups.push(Group {
            labels: if text == "default:" {
                None
            } else {
                Some(labels(text)?)
            },
            at,
            end: at + 1,
        });
    }
    None
}

impl Switch {
    /// The highest value of the cases, where they list every value from 0 to
    /// it once and there is no `default`.
    fn rows(&self) -> Option<u64> {
        let mut ranges = Vec::new();
        for group in &self.groups {
            ranges.extend(group.labels.as_ref()?);
        }
        ranges.sort_unstable();
        let mut next = 0u64;
        for (first, last) in ranges {
            if first != next || last >= MAX_VALUES {
                return None;
            }
            next = last + 1;
        }
        next.checked_sub(1)
    }
}

/// Whether control never goes on behind a line.
fn leaves(line: &str) -> bool {
    let text = line.trim();
    text.starts_with("return ") || text == "return;" || text.starts_with("goto ")
}

/// The unsigned type the variable is declared with, in bits.
fn unsigned_bits(body: &[String], name: &str) -> Option<u32> {
    let mut found = None;
    for (word, bits) in [("uint32_t", 32), ("uint64_t", 64)] {
        let declared = format!("{word} {name}");
        for line in body {
            for (at, _) in line.match_indices(&declared) {
                let before = line[..at].trim_end();
                let after = &line[at + declared.len()..];
                if (before.is_empty() || before.ends_with(';'))
                    && (after.starts_with(';') || after.starts_with(" = "))
                {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(bits);
                }
            }
        }
    }
    found
}

/// Whether the selector `x - 1u` or `(uint32_t)(x - 1)` is unsigned as it is
/// written and computes a value of what no call and no line that only gives
/// another variable a value changes.
fn unsigned_sum(selector: &str) -> bool {
    let unsigned = match selector.strip_prefix("(uint32_t)(") {
        Some(rest) => rest.ends_with(')'),
        None => selector.ends_with('u'),
    };
    unsigned && computes(selector) && split_sum(selector).is_some() == selector.ends_with('u')
}

/// The highest value of `name` for which the test `condition` holds
/// (`below`), or for which it fails.
fn bound(condition: &str, name: &str, below: bool) -> Option<u64> {
    let rest = condition.strip_prefix(name).or_else(|| {
        condition
            .strip_prefix('(')?
            .strip_prefix(name)?
            .strip_prefix(')')
    })?;
    let (inclusive, exclusive) = if below {
        (" <= ", " < ")
    } else {
        (" > ", " >= ")
    };
    if let Some(value) = rest.strip_prefix(inclusive) {
        return number(value);
    }
    number(rest.strip_prefix(exclusive)?)?.checked_sub(1)
}

/// Give each `switch` behind the test of its table's bounds the other arm of
/// that test as its `default`. `own` are the function's parameters.
pub(super) fn join_guards(body: &mut Vec<String>, own: &[String]) -> bool {
    let mut changed = false;
    let mut head = 0;
    while head < body.len() {
        if let Some(switch) = switch_at(body, head)
            && let Some(joined) = joined(body, &switch, own)
        {
            *body = joined;
            changed = true;
        }
        head += 1;
    }
    changed
}

fn joined(body: &[String], switch: &Switch, own: &[String]) -> Option<Vec<String>> {
    let name = switch.selector.as_str();
    let rows = switch.rows()?;
    let sum = unsigned_sum(name);
    if !sum && (unsigned_bits(body, name).is_none() || address_taken(body, name)) {
        return None;
    }
    // The values computed between the test and the `switch`.
    let mut first = switch.head;
    let mut between = Vec::new();
    while between.len() < MAX_BETWEEN
        && let Some(at) = first.checked_sub(1)
        && indent(&body[at]) == switch.indent
        && let Some((target, value)) = body[at]
            .trim()
            .strip_suffix(';')
            .and_then(|step| step.split_once(" = "))
        && target != name
        && !(sum && mentions(name, target))
        && target.starts_with('v')
        && number(&target[1..]).is_some()
        && computes(value)
        && (!loads(value, own) || jump_target(body, at, value, own))
    {
        between.push(target.to_owned());
        first = at;
    }
    let test = first.checked_sub(1)?;
    let margin = " ".repeat(switch.indent);
    let mut lines: Vec<String> = Vec::with_capacity(body.len());
    // Where the first line between them, and the `switch`, come to stand.
    let start;
    if let Some(outer) = switch.indent.checked_sub(STEP)
        && indent(&body[test]) == outer
        && let Some(condition) = body[test]
            .trim()
            .strip_prefix("if (")
            .and_then(|rest| rest.strip_suffix(") {"))
        && bound(condition, name, true) == Some(rows)
        && body.get(switch.close + 1).map(String::as_str)
            == Some(&format!("{}}}", " ".repeat(outer)))
    {
        // `if (v1 <= H) { switch (v1) { .. } }`: the other values go on
        // behind it, as those of no case do.
        lines.extend_from_slice(&body[..test]);
        start = lines.len();
        let shift = |line: &String| line[STEP..].to_owned();
        lines.extend(body[first..=switch.head].iter().map(shift));
        let mut kept = 0;
        for (index, group) in switch.groups.iter().enumerate() {
            let alone = body[group.at + 1..group.end]
                .iter()
                .map(|line| line.trim())
                .eq(["break;"]);
            // Nothing runs into it: the group before it leaves.
            let entered = index > 0 && {
                let before = &body[switch.groups[index - 1].end - 1];
                !(leaves(before) || before.trim() == "break;")
            };
            let last = index + 1 == switch.groups.len() && kept == 0;
            if alone && !entered && !last {
                continue;
            }
            kept += 1;
            lines.extend(body[group.at..group.end].iter().map(shift));
        }
        lines.push(shift(&body[switch.close]));
        lines.extend_from_slice(&body[switch.close + 2..]);
    } else {
        // `if (v1 > H) return ..;`
        let (guard, other) = other_arm(body, test, switch.indent, |condition| {
            bound(condition, name, false) == Some(rows)
        })?;
        lines.extend_from_slice(&body[..guard]);
        start = lines.len();
        lines.extend_from_slice(&body[first..=switch.head]);
        let mut kept = 0;
        for (index, group) in switch.groups.iter().enumerate() {
            let entered = index > 0 && {
                let before = &body[switch.groups[index - 1].end - 1];
                !(leaves(before) || before.trim() == "break;")
            };
            let last = index + 1 == switch.groups.len() && kept == 0;
            if body[group.at + 1..group.end] == other[..] && !entered && !last {
                continue;
            }
            kept += 1;
            lines.extend_from_slice(&body[group.at..group.end]);
        }
        // The last case may run off the end of the `switch`.
        let before = lines.last()?;
        if !leaves(before) && before.trim() != "break;" {
            lines.push(format!("{margin}    break;"));
        }
        lines.push(format!("{margin}default:"));
        lines.extend(other);
        lines.extend_from_slice(&body[switch.close..]);
    }
    // What stood between them now runs for every value.
    if !between.is_empty() {
        let flow = Flow::of(&lines)?;
        for (index, target) in between.iter().rev().enumerate() {
            if address_taken(&lines, target)
                || !unread_value(&flow, &uses_of(&lines, target), start + index)
            {
                return None;
            }
        }
        lines.drain(start..start + between.len());
    }
    Some(lines)
}

/// The test that ends at line `test`, whose condition `wanted` accepts, where
/// its only arm leaves the function or jumps: its first line, and the arm as
/// the lines of a `default` one level in.
fn other_arm(
    body: &[String],
    test: usize,
    level: usize,
    wanted: impl Fn(&str) -> bool,
) -> Option<(usize, Vec<String>)> {
    let line = &body[test];
    if indent(line) != level {
        return None;
    }
    let inner = " ".repeat(level + STEP);
    let text = line.trim();
    if text != "}" {
        let text = text.strip_prefix("if (")?;
        return text.match_indices(") ").find_map(|(at, end)| {
            let (condition, arm) = (&text[..at], &text[at + end.len()..]);
            (wanted(condition) && leaves(arm)).then(|| (test, vec![format!("{inner}{arm}")]))
        });
    }
    let head = body[..test]
        .iter()
        .rposition(|line| indent(line) <= level)?;
    let condition = body[head]
        .trim()
        .strip_prefix("if (")?
        .strip_suffix(") {")?;
    let arm = &body[head + 1..test];
    let plain = |line: &String| {
        let text = line.trim();
        indent(line) == level + STEP
            && !text.ends_with(':')
            && !text.ends_with('{')
            && !["break", "continue"].iter().any(|word| text.contains(word))
    };
    (indent(&body[head]) == level
        && wanted(condition)
        && arm.len() <= MAX_DEFAULT
        && arm.iter().all(plain)
        && arm.last().is_some_and(|line| leaves(line)))
    .then(|| (head, arm.to_vec()))
}

/// Show the value a `switch` tests before the compiler moved its lowest case
/// to 0, where the text computes the moved one for the `switch` alone.
pub(super) fn source_labels(body: &mut Vec<String>, own: &[String]) -> bool {
    let mut changed = false;
    let mut head = 0;
    while head < body.len() {
        if let Some(switch) = switch_at(body, head)
            && let Some(edits) =
                moved_back(body, &switch, own).or_else(|| moved_inline(body, &switch))
        {
            for (at, line) in edits.into_iter().rev() {
                match line {
                    Some(line) => body[at] = line,
                    None => {
                        body.remove(at);
                        head -= usize::from(at < head);
                    }
                }
            }
            changed = true;
        }
        head += 1;
    }
    changed
}

/// What becomes of lines of a body, by line, in their order.
type Edits = Vec<(usize, Option<String>)>;

/// Whether a line of declarations gives `name` its type and no value.
fn declared_alone(line: &str, name: &str) -> bool {
    line.split_inclusive(';').any(|part| {
        ["uint32_t", "uint64_t"]
            .iter()
            .any(|word| part.trim() == format!("{word} {name};"))
    })
}

/// `x - c` or `x + c`, whose last operator outside every bracket adds the
/// constant: the length of `x`, the operator and `c`. Nothing in it binds
/// less than the operator.
pub(crate) fn split_sum(value: &str) -> Option<(usize, u8, u64)> {
    let code = super::guesses::code_ranges(value);
    let mut depth = 0usize;
    let mut last = None;
    for (offset, byte) in value.bytes().enumerate() {
        if !super::guesses::in_code(&code, offset) {
            continue;
        }
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.checked_sub(1)?,
            _ if depth > 0 => {}
            b'&' | b'|' | b'^' | b'<' | b'?' | b'=' | b',' | b'{' => {
                // `&x`, and `->` below: no binary operator has no space
                // behind it.
                if byte != b'&' || value[offset + 1..].starts_with([' ', '&']) {
                    return None;
                }
            }
            b'>' if !value[..offset].ends_with('-') => return None,
            b'+' | b'-'
                if value[..offset].ends_with(' ') && value[offset + 1..].starts_with(' ') =>
            {
                last = Some((offset, byte));
            }
            _ => {}
        }
    }
    let (offset, operator) = last?;
    let constant = value[offset + 2..].trim();
    // `x - 12u`, where the types make `x` signed.
    let constant = number(constant.strip_suffix('u').unwrap_or(constant))?;
    Some((value[..offset].trim_end().len(), operator, constant))
}

/// The labels of `switch`, each moved by `moved`, `None` where one has no
/// place there or a range would wrap.
fn moved_labels(
    body: &[String],
    switch: &Switch,
    moved: impl Fn(u64) -> Option<u64>,
) -> Option<Edits> {
    let margin = " ".repeat(switch.indent);
    let mut edits = Vec::new();
    for group in &switch.groups {
        let Some(ranges) = &group.labels else {
            continue;
        };
        let names = noted(&body[group.at]);
        let shown = |value: u64| {
            names
                .iter()
                .find(|(known, _)| *known == value)
                .map_or_else(|| literal(value), |(_, name)| (*name).to_owned())
        };
        let mut text = Vec::new();
        for &(first, last) in ranges {
            let (first, last) = (moved(first)?, moved(last)?);
            if first > last {
                return None;
            }
            text.push(if first == last {
                format!("case {}:", shown(first))
            } else {
                format!("case {} ... {}:", shown(first), shown(last))
            });
        }
        edits.push((group.at, Some(format!("{margin}{}", text.join(" ")))));
    }
    Some(edits)
}

/// `switch (x - c)`. How wide the difference is the text does not say, nor
/// whether `x` has a sign: a label is one value of both where neither it nor
/// what it becomes leaves an `int`.
fn moved_inline(body: &[String], switch: &Switch) -> Option<Edits> {
    let selector = switch.selector.as_str();
    // `(uint32_t)(x - c)` has the low half of `x`.
    let (cast, value) = match selector.strip_prefix("(uint32_t)(") {
        Some(rest) => ("(uint32_t)", rest.strip_suffix(')')?),
        None => ("", selector),
    };
    let (length, operator, constant) = split_sum(value)?;
    let whole = &value[..length];
    // The cast binds the operand alone.
    let simple = whole.bytes().all(ident_byte);
    if whole.is_empty() || !cast.is_empty() && !simple {
        return None;
    }
    let int = |value: u64| (value <= i32::MAX as u64).then_some(value);
    let mut edits = vec![(
        switch.head,
        Some(format!(
            "{}switch ({cast}{whole}) {{",
            " ".repeat(switch.indent)
        )),
    )];
    edits.extend(moved_labels(body, switch, |label| {
        let label = int(label)?;
        match operator {
            b'-' => int(label.checked_add(constant)?),
            _ => label.checked_sub(constant),
        }
    })?);
    Some(edits)
}

/// Leaves out the conversion to 64 bits of a variable of 32 bits a `switch`
/// reads.
pub(super) fn bare_selectors(lines: &mut [String]) {
    let mut types = None;
    for head in 0..lines.len() {
        let Some(name) = lines[head]
            .trim_start()
            .strip_prefix("switch (")
            .and_then(|rest| rest.strip_suffix(") {"))
            .and_then(|selector| {
                let wide = ["(uint64_t)", "(int64_t)"];
                let rest = wide.iter().find_map(|wide| selector.strip_prefix(wide))?;
                Some(rest.strip_prefix("(int32_t)").unwrap_or(rest))
            })
            .filter(|name| !name.is_empty() && name.bytes().all(ident_byte))
        else {
            continue;
        };
        let types = types.get_or_insert_with(|| super::declared_types::declared_types(lines));
        let narrow = (types.get(name).and_then(Option::as_ref))
            .is_some_and(|ty| matches!(ty.as_str(), "int32_t" | "uint32_t"));
        let Some(switch) = switch_at(lines, head).filter(|_| narrow) else {
            continue;
        };
        let small = |group: &Group| {
            (group.labels.iter().flatten()).all(|&(_, last)| last <= i32::MAX as u64)
        };
        if switch.groups.iter().all(small) {
            lines[head] = format!("{}switch ({name}) {{", " ".repeat(switch.indent));
        }
    }
}

/// `line`, whose code names the unsigned `name` only where it compares it
/// with constants, `name > 8`, with the difference `sum` in its place.
fn compared(line: &str, name: &str, sum: &str) -> Option<String> {
    let mut out = String::new();
    let mut from = 0;
    for at in places(line, name) {
        let rest = &line[at + name.len()..];
        let (operator, rest) = rest.strip_prefix(' ')?.split_once(' ')?;
        let end = rest.find([')', ' ', ';']).unwrap_or(rest.len());
        let after = rest[end..].trim_start();
        let opens = ["(", "&& ", "|| "]
            .iter()
            .any(|open| line[..at].ends_with(open));
        if !matches!(operator, "<" | "<=" | ">" | ">=" | "==" | "!=")
            || !opens
            || number(&rest[..end]).is_none()
            || !(after.starts_with(')') || after.starts_with("&& ") || after.starts_with("|| "))
        {
            return None;
        }
        out.push_str(&line[from..at]);
        out.push_str(sum);
        from = at + name.len();
    }
    out.push_str(&line[from..]);
    Some(out)
}

/// `line` without the value a statement on it alone gives a variable by a
/// copy of `name`, `v2 = v1;` or `uint64_t v2 = (int32_t)v1;`, where nothing
/// reads it there: the type stays, for the values the variable takes later.
fn without_copy(
    body: &[String],
    at: usize,
    name: &str,
    own: &[String],
    flow: Option<&Flow>,
) -> Option<Option<String>> {
    let line = &body[at];
    let (left, value) = line.trim().strip_suffix(';')?.split_once(" = ")?;
    let (ty, target) = left.rsplit_once(' ').unwrap_or(("", left));
    let numbered = |word: &str| {
        word.strip_prefix('v')
            .is_some_and(|digits| number(digits).is_some() && !digits.starts_with("0x"))
    };
    if !numbered(target)
        || target == name
        || mentions(value, target)
        || !["", "uint32_t", "int32_t", "uint64_t", "int64_t"].contains(&ty)
        || !computes(value)
        || (loads(value, own) && !jump_target(body, at, value, own))
        || address_taken(body, target)
        || !unread_value(flow?, &uses_of(body, target), at)
    {
        return None;
    }
    let others = (0..body.len()).any(|other| other != at && mentions(&body[other], target));
    // No arm is left empty.
    if at > 0
        && body[at - 1].ends_with('{')
        && (body.get(at + 1)).is_some_and(|next| next.trim_start().starts_with('}'))
    {
        return None;
    }
    Some((!ty.is_empty() && others).then(|| format!("{}{ty} {target};", " ".repeat(indent(line)))))
}

/// `value` without the parentheses all of it is in: `(v2 >> 3)`.
fn bare(value: &str) -> &str {
    let mut depth = 0usize;
    let whole = value.starts_with('(')
        && !value.contains(['"', '\''])
        && value.bytes().enumerate().all(|(at, byte)| {
            match byte {
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth > 0 || at + 1 == value.len()
        });
    if whole {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

fn moved_back(body: &[String], switch: &Switch, own: &[String]) -> Option<Edits> {
    let name = switch.selector.as_str();
    let bits = unsigned_bits(body, name)?;
    let mask = if bits == 64 {
        u64::MAX
    } else {
        (1 << bits) - 1
    };
    // A comment that names it, `/* r8=v1? */`, says what a register holds.
    let commented = |line: &String| {
        let words = line.match_indices(name).filter(|(at, _)| {
            !line[..*at].bytes().next_back().is_some_and(ident_byte)
                && !line[at + name.len()..]
                    .bytes()
                    .next()
                    .is_some_and(ident_byte)
        });
        words.count() != places(line, name).len()
    };
    if address_taken(body, name) || body.iter().any(commented) {
        return None;
    }
    // Named where it is declared, given its one value and tested.
    let mut step = None;
    let mut others = Vec::new();
    for (at, line) in body.iter().enumerate() {
        let named = places(line, name).len();
        if named == 0 || at == switch.head {
            continue;
        }
        let Some((before, after)) = line.split_once(&format!("{name} = ")) else {
            // `uint32_t v1; uint64_t v2;`
            if named != 1 || !declared_alone(line, name) {
                others.push(at);
            }
            continue;
        };
        let declares = matches!(before.trim(), "" | "uint32_t" | "uint64_t");
        if named != 1 || !declares || step.is_some() || mentions(after, name) {
            return None;
        }
        step = Some((at, line.len() - after.len()));
    }
    let (at, from) = step?;
    let line = &body[at];
    let code = super::guesses::code_ranges(line);
    let end = from
        + line[from..]
            .match_indices(';')
            .map(|(offset, _)| offset)
            .find(|&offset| super::guesses::in_code(&code, from + offset))?;
    let value = &line[from..end];
    let (length, operator, constant) = split_sum(value)?;
    // A 64-bit variable may hold a difference taken in 32 bits, which wraps
    // earlier: the same below 2^31 alone.
    let whole = |last: u64| match bits {
        64 => {
            operator == b'-'
                && last
                    .checked_add(constant)
                    .is_some_and(|value| value <= i32::MAX as u64)
        }
        _ => constant <= mask,
    };
    let bias = if operator == b'-' {
        constant
    } else {
        constant.wrapping_neg()
    } & mask;
    let mut edits = vec![(
        at,
        Some(format!(
            "{}{}{}",
            &line[..from],
            bare(&value[..length]),
            &line[end..]
        )),
    )];
    if !others.is_empty() {
        let sum = format!("{name} {} {}", operator as char, literal(constant));
        let flow = Flow::of(body);
        for at in others {
            // A test reads the difference in the width of the variable. One
            // of 64 bits holds a wrapped 32-bit difference otherwise.
            let test = (bits == 32)
                .then(|| compared(&body[at], name, &sum))
                .flatten();
            let line = match test {
                Some(line) => Some(line),
                None => without_copy(body, at, name, own, flow.as_ref())?,
            };
            edits.push((at, line));
        }
    }
    edits.extend(moved_labels(body, switch, |label| {
        (label <= mask && whole(label)).then(|| label.wrapping_add(bias) & mask)
    })?);
    edits.sort_by_key(|(at, _)| *at);
    Some(edits)
}

#[cfg(test)]
#[path = "switch_text_tests.rs"]
mod tests;
