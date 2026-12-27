//! A block of a loop that stands behind the loop, back in it (the
//! `--readable` view).
//!
//! A block that jumps of a loop lead to may be printed out of line:
//!
//! ```c
//! for (i = 0; i < 9; i++) {
//!     if (a[i] == 0) goto L_2000;
//!     if (b[i] == 0) goto L_2000;
//! L_1000:
//! }
//! return;
//! L_2000:
//! use(i);
//! goto L_1000;
//! ```
//!
//! [`apply`] moves it to where its closing `goto` goes. The lines before that
//! place get a `continue;` where the loop's body ends there, a `goto` over the
//! block where another line follows, and nothing where they do not fall
//! through. The block moves where the line before it does not fall through,
//! all jumps to it stand in that loop and in the arm of it the block comes to,
//! and the text has no more `goto`s then.
//!
//! C++ refuses a jump past what a variable of an open block starts with. A
//! variable a jump would pass at the new place is declared above, `uint16_t
//! v3;`, and gets its value where it did.

use std::collections::HashSet;

use super::guesses::{declaration, ident_byte};
use super::tail_copies::{declared, numbered};
use super::text_flow::{Flow, code};
use super::unread_text::{code_behind, mentions, parameters};

/// Blocks moved in one function.
const MOST: usize = 64;

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The name of the label `text` is.
fn label(text: &str) -> Option<&str> {
    text.strip_suffix(':')
        .filter(|name| *name != "default" && !name.is_empty() && name.bytes().all(ident_byte))
}

/// The label an unconditional jump goes to.
fn target(text: &str) -> Option<&str> {
    text.strip_prefix("goto ")?.strip_suffix(';')
}

/// The label a line jumps to, under a condition or not.
fn jumps_to(text: &str) -> Option<&str> {
    let at = text.rfind("goto ")?;
    let before = &text[..at];
    (before.is_empty() || before.ends_with(' ')).then(|| target(&text[at..]))?
}

/// Whether nothing runs on past the line.
fn leaves(text: &str) -> bool {
    target(text).is_some()
        || matches!(text, "return;" | "break;" | "continue;")
        || text.starts_with("return ")
}

/// What a `continue;` belongs to, and a `break;`, too.
const LOOPS: [&str; 3] = ["for (", "while (", "do {"];
const LEFT: [&str; 4] = ["for (", "while (", "do {", "switch ("];

/// The blocks of `texts` one of `words` opens: the lines of the head and of
/// the closing bracket.
fn opened(body: &[String], texts: &[String], words: &[&str]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut open: Vec<(usize, bool)> = Vec::new();
    for (at, text) in texts.iter().enumerate() {
        if text.starts_with('}')
            && let Some((head, repeats)) = open.pop()
            && repeats
            && indent(&body[head]) == indent(&body[at])
        {
            out.push((head, at));
        }
        if text.ends_with('{') {
            let repeats = words.iter().any(|word| text.starts_with(word));
            open.push((at, repeats));
        }
    }
    out
}

fn innermost(loops: &[(usize, usize)], at: usize) -> Option<(usize, usize)> {
    (loops.iter().copied())
        .filter(|(head, end)| *head < at && at < *end)
        .max()
}

/// The lines of the block at the label of line `at`, which end with its
/// closing jump: `at..=end`.
fn block(body: &[String], texts: &[String], at: usize) -> Option<usize> {
    let level = indent(body.get(at + 1)?);
    if indent(&body[at]) + 4 != level {
        return None;
    }
    for end in at + 1..body.len() {
        let here = indent(&body[end]);
        let marks = label(&texts[end]).is_some();
        if texts[end].is_empty() || here < level && !(marks && here + 4 == level) {
            return None;
        }
        if here == level && leaves(&texts[end]) {
            return Some(end);
        }
    }
    None
}

/// Each jump, of a `switch` to its labels, too, past the value a variable of
/// an open block starts with, which C++ refuses: the label and the variable's
/// line.
fn skipped_values(body: &[String]) -> Vec<(String, String)> {
    let texts: Vec<String> = body.iter().map(|line| code(line)).collect();
    let blocks = opened(body, &texts, &[""]);
    let switches = opened(body, &texts, &["switch ("]);
    let made: Vec<(usize, usize)> = (0..texts.len())
        .filter(|&at| {
            texts[at].contains('=')
                && !texts[at].starts_with("for (")
                && !made_by(&texts[at]).is_empty()
        })
        .map(|at| {
            (
                at,
                innermost(&blocks, at).map_or(texts.len(), |(_, end)| end),
            )
        })
        .collect();
    let mut out = Vec::new();
    for (at, text) in texts.iter().enumerate() {
        let jump = if let Some(name) = jumps_to(text) {
            (texts.iter().position(|text| label(text) == Some(name))).map(|to| (at, to))
        } else if text.starts_with("case ") || text.starts_with("default:") {
            innermost(&switches, at).map(|(head, _)| (head, at))
        } else {
            None
        };
        let Some((from, to)) = jump else { continue };
        for &(value, end) in &made {
            if value < to && to < end && !(value < from && from < end) {
                out.push((texts[to].clone(), texts[value].clone()));
            }
        }
    }
    out.sort();
    out
}

/// The type a declaration `T v3 = x;` gives the variable, where `T v3;` and
/// `v3 = x;` do the same. Other types than these: none.
fn plain_type<'l>(line: &'l str, name: &str) -> Option<&'l str> {
    const TYPES: [&str; 14] = [
        "uint8_t",
        "uint16_t",
        "uint32_t",
        "uint64_t",
        "int8_t",
        "int16_t",
        "int32_t",
        "int64_t",
        "bool",
        "float",
        "double",
        "int",
        "unsigned int",
        "char",
    ];
    let (left, _) = line.trim_start().split_once(" = ")?;
    let ty = left.strip_suffix(name)?;
    let simple = |byte: u8| ident_byte(byte) || matches!(byte, b' ' | b':');
    let plain = match ty.trim_end_matches('*') {
        of if of.len() < ty.len() => of.ends_with(' ') && of.bytes().all(simple),
        of => TYPES.contains(&of.trim_end()),
    };
    plain.then_some(ty)
}

/// `body` with the variable line `at` declares declared above all statements.
fn above(body: &[String], at: usize, own: &[String]) -> Option<Vec<String>> {
    let [name] = <[String; 1]>::try_from(made_by(&body[at])).ok()?;
    let once = (body.iter().flat_map(|line| made_by(line))).filter(|other| *other == name);
    if !numbered(&name) || own.contains(&name) || once.count() != 1 {
        return None;
    }
    let ty = plain_type(&body[at], &name)?.to_owned();
    let mut out = body.to_vec();
    let indent = indent(&body[at]);
    out[at] = format!("{}{}", " ".repeat(indent), &body[at][indent + ty.len()..]);
    let bare = |line: &String| {
        let text = code(line);
        text.starts_with("extern ")
            || !text.contains('=')
                && text.ends_with(';')
                && (text.starts_with("struct ") || !made_by(line).is_empty())
    };
    let first = body.iter().position(|line| !bare(line))?;
    if first > at {
        return None;
    }
    let same = |line: &String| {
        (line
            .strip_prefix("    ")
            .and_then(|line| line.strip_prefix(&ty)))
        .and_then(|names| names.strip_suffix(';'))
        .is_some_and(|names| names.split(", ").all(numbered))
    };
    match out[..first].iter().position(same) {
        Some(line) if !ty.ends_with('*') => {
            out[line].pop();
            out[line].push_str(&format!(", {name};"));
        }
        _ => out.insert(first, format!("    {ty}{name};")),
    }
    Some(out)
}

/// `new` with every variable declared above that a jump passes there and none
/// in `old`, what [`skipped_values`] told of the text before.
fn declared_above(
    mut new: Vec<String>,
    old: &[(String, String)],
    own: &[String],
) -> Option<Vec<String>> {
    fn count(of: &[(String, String)], pair: &(String, String)) -> usize {
        of.iter().filter(|other| *other == pair).count()
    }
    for _ in 0..=new.len() {
        let skipped = skipped_values(&new);
        let Some((_, value)) = (skipped.iter())
            .find(|&pair| count(&skipped, pair) > count(old, pair))
            .cloned()
        else {
            return Some(new);
        };
        let at = new.iter().position(|line| code(line) == value)?;
        new = above(&new, at, own)?;
    }
    None
}

fn gotos(body: &[String]) -> usize {
    (body.iter().filter(|line| jumps_to(&code(line)).is_some())).count()
}

/// The block to move and the label it goes before.
struct Move {
    from: usize,
    end: usize,
    to: usize,
    /// What the lines before the label run on with.
    over: Option<String>,
}

fn step(body: &[String], own: &[String]) -> Option<Vec<String>> {
    let texts: Vec<String> = body.iter().map(|line| code(line)).collect();
    let loops = opened(body, &texts, &LOOPS);
    let left = opened(body, &texts, &LEFT);
    let blocks = opened(body, &texts, &[""]);
    let skipped = skipped_values(body);
    let before = |mut at: usize| {
        while at > 0 {
            at -= 1;
            if label(&texts[at]).is_none() {
                return Some(at);
            }
        }
        None
    };
    for (from, text) in texts.iter().enumerate() {
        let Some(name) = label(text) else { continue };
        // One label, which nothing runs on into.
        if from == 0
            || !leaves(&texts[from - 1])
            || indent(&body[from - 1]) != indent(&body[from]) + 4
        {
            continue;
        }
        let Some(end) = block(body, &texts, from) else {
            continue;
        };
        let Some(to) = target(&texts[end])
            .and_then(|back| texts.iter().position(|text| label(text) == Some(back)))
        else {
            continue;
        };
        let Some(inside) = innermost(&loops, to).filter(|_| to < from) else {
            continue;
        };
        if inside.0 <= from && from <= inside.1 {
            continue;
        }
        // From the loop, and none into an arm it is not in itself.
        let around = innermost(&blocks, to).unwrap_or(inside);
        let mut entries = (0..texts.len()).filter(|&at| jumps_to(&texts[at]) == Some(name));
        if !entries.all(|at| around.0 < at && at < around.1) {
            continue;
        }
        // One of a loop outside the block would be of another loop there.
        let stays = |word: &str, of: &[(usize, usize)]| {
            (from..=end)
                .filter(|&at| texts[at].ends_with(word))
                .all(|at| innermost(of, at).is_some_and(|(head, _)| from < head))
        };
        if !stays("break;", &left) || !stays("continue;", &loops) {
            continue;
        }
        if !names_stay(body, (from, end), inside, own)
            || !names_seen(body, &blocks, (from, end), to)
        {
            continue;
        }
        let Some(last) = before(to) else { continue };
        let after =
            (to + 1..body.len()).find(|&at| label(&texts[at]).is_none() && texts[at] != ";");
        let over = if leaves(&texts[last]) && indent(&body[last]) == indent(&body[to]) + 4 {
            None
        } else if after == Some(inside.1) {
            Some("continue;".to_owned())
        } else {
            Some(texts[end].clone())
        };
        let new = moved(
            body,
            &Move {
                from,
                end,
                to,
                over,
            },
        );
        if gotos(&new) > gotos(body) {
            continue;
        }
        if let Some(new) = declared_above(new, &skipped, own)
            && Flow::of(&new).is_some()
        {
            return Some(new);
        }
    }
    None
}

/// The variables a line declares, in the head of a loop, too.
fn made_by(line: &str) -> Vec<String> {
    let text = code(line);
    if let Some(head) = text.strip_prefix("for (") {
        return declared(head.split(';').next().unwrap_or_default());
    }
    match ["if (", "while (", "switch (", "}"]
        .iter()
        .any(|word| text.starts_with(word))
    {
        true => Vec::new(),
        false => declared(&text),
    }
}

/// Whether every name the block has means the same in the loop `inside`:
/// what the block declares is named nowhere else, and what it names is
/// declared nowhere in the loop.
fn names_stay(
    body: &[String],
    (from, end): (usize, usize),
    inside: (usize, usize),
    own: &[String],
) -> bool {
    let made: Vec<String> = body[from..=end]
        .iter()
        .flat_map(|line| made_by(line))
        .collect();
    let once: HashSet<&String> = made.iter().collect();
    let elsewhere = |name: &str| {
        (body.iter().enumerate())
            .any(|(at, line)| !(from..=end).contains(&at) && mentions(line, name))
    };
    // One name for two variables: which one the block has may change.
    let mut all: Vec<String> = body.iter().flat_map(|line| made_by(line)).collect();
    all.sort();
    let twice = |name: &String| {
        all.iter().filter(|other| *other == name).count() > 1
            && body[from..=end].iter().any(|line| mentions(line, name))
    };
    if all.iter().any(twice)
        || once.len() != made.len()
        || made
            .iter()
            .any(|name| own.contains(name) || elsewhere(name))
    {
        return false;
    }
    !body[inside.0..=inside.1]
        .iter()
        .flat_map(|line| made_by(line))
        .any(|name| body[from..=end].iter().any(|line| mentions(line, &name)))
}

/// Whether every variable the block names and does not declare is declared
/// before line `to`, in a block open there.
fn names_seen(
    body: &[String],
    blocks: &[(usize, usize)],
    (from, end): (usize, usize),
    to: usize,
) -> bool {
    (body.iter().enumerate())
        .filter(|(at, _)| !(from..=end).contains(at))
        .flat_map(|(at, line)| made_by(line).into_iter().map(move |name| (at, name)))
        .filter(|(_, name)| body[from..=end].iter().any(|line| mentions(line, name)))
        .all(|(at, _)| {
            // A `for` declares for its own lines.
            let own = blocks.iter().find(|(head, _)| *head == at).copied();
            let open = own.or_else(|| innermost(blocks, at));
            at < to && open.is_none_or(|(_, last)| to < last)
        })
}

fn moved(body: &[String], step: &Move) -> Vec<String> {
    let place = indent(&body[step.to]);
    let was = indent(&body[step.from]);
    let shifted = |line: &String| {
        let deeper = place + indent(line) - was.min(indent(line));
        format!("{}{}", " ".repeat(deeper), line.trim_start())
    };
    let mut out = Vec::with_capacity(body.len() + 1);
    out.extend_from_slice(&body[..step.to]);
    if let Some(over) = &step.over {
        out.push(format!("{}{over}", " ".repeat(place + 4)));
    }
    out.extend(body[step.from..step.end].iter().map(shifted));
    out.extend_from_slice(&body[step.to..step.from]);
    out.extend_from_slice(&body[step.end + 1..]);
    // The label is one only as long as something goes to it.
    let texts: Vec<String> = out.iter().map(|line| code(line)).collect();
    let back = code(&body[step.to]);
    let goes = |text: &String| jumps_to(text).is_some() && jumps_to(text) == label(&back);
    if !texts.iter().any(goes) {
        let mut at = 0;
        out.retain(|_| {
            at += 1;
            texts[at - 1] != back
        });
    }
    out
}

/// Move the blocks of loops back into them: see the module.
pub(super) fn apply(lines: &mut Vec<String>) {
    let Some(at) = declaration(lines) else {
        return;
    };
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return;
    };
    if code_behind(&lines[at + 2 + end..])
        || !lines[at + 1..at + 1 + end]
            .iter()
            .any(|line| line.contains("goto "))
    {
        return;
    }
    let mut body = lines[at + 1..at + 1 + end].to_vec();
    if Flow::of(&body).is_none() {
        return;
    }
    let own = parameters(&lines[at]);
    let mut changed = false;
    for _ in 0..MOST {
        let Some(new) = step(&body, &own) else {
            break;
        };
        body = new;
        changed = true;
    }
    if changed {
        lines.splice(at + 1..at + 1 + end, body);
    }
}

#[cfg(test)]
#[path = "loop_blocks_tests.rs"]
mod tests;
