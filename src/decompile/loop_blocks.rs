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
//! [`apply`] moves it to where its closing `goto` goes, or, where it leaves the
//! function or ends with it, to the one label before it that it jumps to. The
//! block may be a loop whose body starts with the label. The lines before that
//! place get a `continue;` where the loop's body ends there, a `goto` over the
//! block where another line follows, and nothing where they do not fall
//! through. The block moves where the line before it does not fall through,
//! all jumps to it, and to a label in it, from outside the block stand in that
//! loop and in the arm of it the block comes to, and the text has fewer
//! `goto`s then, or as many and the block has [`LONG`] lines or more. The new
//! text has to pass [`same_order::same`].
//!
//! C++ refuses a jump past what a variable of an open block starts with. A
//! variable a jump would pass at the new place is declared above, `uint16_t
//! v3;`, and gets its value where it did.

use std::collections::{HashMap, HashSet};

use super::guesses::{declaration, ident_byte};
use super::same_order;
use super::tail_copies::{declared, numbered};
use super::text_flow::{Flow, code};
use super::unread_text::{code_behind, mentions, parameters};

/// Blocks moved in one function, and the lines it may have.
const MOST: usize = 64;
const MAX_LINES: usize = 4_000;
/// Lines of a block that moves though the text has as many jumps then.
const LONG: usize = 6;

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
        || returns_behind(text)
}

/// Whether the line is statements and a `return;`, `f(); return;`.
fn returns_behind(text: &str) -> bool {
    text.ends_with("; return;")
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

/// The label a jump to the block of line `at` names, and the indentation of
/// the block: a label, or the head of a loop without a test whose body starts
/// with one, which a jump enters as the head does.
fn entry<'l>(body: &[String], texts: &'l [String], at: usize) -> Option<(&'l str, usize)> {
    let next = body.get(at + 1)?;
    if let Some(name) = label(&texts[at]) {
        let level = indent(next);
        return (indent(&body[at]) + 4 == level).then_some((name, level));
    }
    let heads = matches!(texts[at].as_str(), "while (true) {" | "do {");
    Some((label(&texts[at + 1]).filter(|_| heads)?, indent(&body[at])))
}

/// The lines of the block at line `at`, of indentation `level`, which end
/// with the first line nothing runs on past, or with the function: `at..=end`.
fn block(body: &[String], texts: &[String], at: usize, level: usize) -> Option<usize> {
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
    (level == 4)
        .then_some(body.len() - 1)
        .filter(|&end| end > at)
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
    let labels: HashMap<&str, usize> = (texts.iter().enumerate())
        .filter_map(|(at, text)| Some((label(text)?, at)))
        .collect();
    let mut out = Vec::new();
    for (at, text) in texts.iter().enumerate() {
        let jump = if let Some(name) = jumps_to(text) {
            labels.get(name).map(|&to| (at, to))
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
    const TYPES: [&str; 18] = [
        "uint8_t",
        "uint16_t",
        "uint32_t",
        "uint64_t",
        "uint128_t",
        "__m128",
        "__m128d",
        "__m128i",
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
    // `struct List<struct Item *, bool (*)(int)> *`.
    let named = |byte: u8| simple(byte) || b"<>,()*".contains(&byte);
    let plain = match ty.trim_end_matches('*') {
        of if of.len() < ty.len() => of.ends_with(' ') && of.bytes().all(named),
        of if of.starts_with("enum ") => of.bytes().all(simple),
        of => TYPES.contains(&of.trim_end()),
    };
    plain.then_some(ty)
}

/// A variable whose declaration goes above the statements.
pub(super) struct Rises {
    at: usize,
    ty: String,
    name: String,
}

/// How often `body` declares each name.
pub(super) fn times_made(body: &[String]) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    for name in body.iter().flat_map(|line| made_by(line)) {
        *out.entry(name).or_default() += 1;
    }
    out
}

/// The variable line `at` declares, where `T v3;` above all statements and
/// `v3 = x;` here say the same.
pub(super) fn rises(
    body: &[String],
    at: usize,
    own: &[String],
    times: &HashMap<String, usize>,
) -> Option<Rises> {
    let [name] = <[String; 1]>::try_from(made_by(&body[at])).ok()?;
    // Such a line gives the variable no value in the end.
    let nothing = body[at].contains(crate::types::present::GIVES_NOTHING);
    if nothing || !numbered(&name) || own.contains(&name) || times.get(&name) != Some(&1) {
        return None;
    }
    let ty = plain_type(&body[at], &name)?.to_owned();
    Some(Rises { at, ty, name })
}

/// `body` with the variables of `rising` declared above all statements.
pub(super) fn above(body: &[String], rising: &[Rises]) -> Option<Vec<String>> {
    let bare = |line: &String| {
        let text = code(line);
        text.starts_with("extern ")
            || !text.contains('=')
                && text.ends_with(';')
                && (text.starts_with("struct ") || !made_by(line).is_empty())
    };
    let first = body.iter().position(|line| !bare(line))?;
    let mut top = body[..first].to_vec();
    let mut rest = body[first..].to_vec();
    for Rises { at, ty, name } in rising {
        let line = &mut rest[at.checked_sub(first)?];
        let indent = indent(line);
        line.replace_range(indent..indent + ty.len(), "");
        let same = |line: &String| {
            (line
                .strip_prefix("    ")
                .and_then(|line| line.strip_prefix(ty.as_str())))
            .and_then(|names| names.strip_suffix(';'))
            .is_some_and(|names| names.split(", ").all(numbered))
        };
        match top.iter().position(same) {
            Some(line) if !ty.ends_with('*') => {
                top[line].pop();
                top[line].push_str(&format!(", {name};"));
            }
            _ => top.push(format!("    {ty}{name};")),
        }
    }
    top.append(&mut rest);
    Some(top)
}

/// `new` with every variable declared above that a jump passes there and none
/// in `old`, what [`skipped_values`] told of the text before.
fn declared_above(
    mut new: Vec<String>,
    old: &[(String, String)],
    own: &[String],
) -> Option<Vec<String>> {
    for _ in 0..=new.len() {
        // Both lists are in order.
        let skipped = skipped_values(&new);
        let mut before = old.iter().peekable();
        let mut values: HashSet<&String> = HashSet::new();
        for pair in &skipped {
            while before.next_if(|other| *other < pair).is_some() {}
            if before.next_if_eq(&pair).is_none() {
                values.insert(&pair.1);
            }
        }
        if values.is_empty() {
            return Some(new);
        }
        let times = times_made(&new);
        let mut rising = Vec::new();
        for (at, line) in new.iter().enumerate() {
            if values.remove(&code(line)) {
                rising.push(rises(&new, at, own, &times)?);
            }
        }
        new = above(&new, &rising).filter(|_| values.is_empty())?;
    }
    None
}

/// The lines of a body as the search for a block reads them.
struct Lines<'b> {
    body: &'b [String],
    texts: &'b [String],
    labels: HashMap<&'b str, usize>,
    jumps: HashMap<&'b str, Vec<usize>>,
    loops: Vec<(usize, usize)>,
    /// What a `break;` leaves.
    left: Vec<(usize, usize)>,
    blocks: Vec<(usize, usize)>,
}

impl<'b> Lines<'b> {
    fn of(body: &'b [String], texts: &'b [String]) -> Option<Lines<'b>> {
        let mut labels = HashMap::new();
        let mut jumps: HashMap<&str, Vec<usize>> = HashMap::new();
        for (at, text) in texts.iter().enumerate() {
            if let Some(name) = label(text)
                && labels.insert(name, at).is_some()
            {
                return None;
            }
            if let Some(name) = jumps_to(text) {
                jumps.entry(name).or_default().push(at);
            }
        }
        Some(Lines {
            body,
            texts,
            labels,
            jumps,
            loops: opened(body, texts, &LOOPS),
            left: opened(body, texts, &LEFT),
            blocks: opened(body, texts, &[""]),
        })
    }

    fn gotos(&self) -> usize {
        self.jumps.values().map(Vec::len).sum()
    }

    /// The line of the label the block goes on at: that of its closing
    /// `goto`, or where it ends with the function the one label it jumps to
    /// before it.
    fn back(&self, (from, end): (usize, usize)) -> Option<usize> {
        if let Some(name) = target(&self.texts[end]) {
            return self.labels.get(name).copied();
        }
        let mut places: Vec<usize> = (self.texts[from..=end].iter())
            .filter_map(|text| self.labels.get(jumps_to(text)?).copied())
            .filter(|&place| place < from)
            .collect();
        places.dedup();
        match places[..] {
            [place] => Some(place),
            _ => None,
        }
    }

    /// Where the block at line `from` goes.
    fn goes(&self, from: usize, own: &[String]) -> Option<Move> {
        let (body, texts) = (self.body, self.texts);
        let (name, level) = entry(body, texts, from)?;
        // One label, which nothing runs on into.
        if from == 0 || !leaves(&texts[from - 1]) || indent(&body[from - 1]) != level {
            return None;
        }
        let end = block(body, texts, from, level)?;
        // A jump to a jump is no block.
        if end == from + 1 {
            return None;
        }
        let back = self.back((from, end))?;
        let inside = innermost(&self.loops, back).filter(|_| back < from)?;
        if inside.0 <= from && from <= inside.1 {
            return None;
        }
        // From the loop, and none into an arm it is not in itself.
        let around = innermost(&self.blocks, back).unwrap_or(inside);
        let enters = |at: &usize| around.0 < *at && *at < around.1;
        let entries = self.jumps.get(name)?;
        let own_jump = |at: &usize| (from..=end).contains(at);
        // A label in the block may have jumps of its own, the block's too.
        let mut inner = (from + 1..=end)
            .filter_map(|at| self.jumps.get(label(&texts[at])?))
            .flatten();
        if !entries.iter().all(|at| enters(at) || own_jump(at))
            || !entries.iter().any(enters)
            || !inner.all(|at| enters(at) || own_jump(at))
        {
            return None;
        }
        // One of a loop outside the block would be of another loop there.
        let stays = |word: &str, of: &[(usize, usize)]| {
            (from..=end)
                .filter(|&at| texts[at].ends_with(word))
                .all(|at| innermost(of, at).is_some_and(|(head, _)| from <= head))
        };
        if !stays("break;", &self.left) || !stays("continue;", &self.loops) {
            return None;
        }
        // Other labels may stand at the place, each with jumps of its own.
        let mut to = back;
        while to > 0 && label(&texts[to - 1]).is_some() {
            to -= 1;
        }
        let last = to.checked_sub(1)?;
        let after =
            (back + 1..body.len()).find(|&at| label(&texts[at]).is_none() && texts[at] != ";");
        let over = if leaves(&texts[last]) && indent(&body[last]) == indent(&body[back]) + 4 {
            None
        } else if after == Some(inside.1) {
            Some("continue;".to_owned())
        } else {
            Some(format!("goto {};", label(&texts[back])?))
        };
        let closing = if target(&texts[end]).is_some() {
            Closing::Goes
        } else if leaves(&texts[end]) {
            Closing::Stays
        } else if texts
            .iter()
            .any(|text| text == "return;" || returns_behind(text))
        {
            Closing::Returns
        } else {
            return None;
        };
        // The closing `goto` goes, and `over` may be a new one.
        let jumps = over.as_deref().and_then(target).is_some();
        // At the head of the loop it would hide what the loop does first.
        if jumps && (end - from <= LONG || last == inside.0) {
            return None;
        }
        if !names_stay(body, (from, end), inside, own)
            || !names_seen(body, &self.blocks, (from, end), to)
        {
            return None;
        }
        Some(Move {
            from,
            end,
            to,
            back,
            level,
            over,
            closing,
        })
    }
}

/// The block to move, `from..=end`, and the line it goes before.
struct Move {
    from: usize,
    end: usize,
    to: usize,
    /// The label it goes on at.
    back: usize,
    /// The indentation of its lines.
    level: usize,
    /// What the lines before the place run on with.
    over: Option<String>,
    closing: Closing,
}

/// The last line of a block at the new place.
#[derive(Clone, Copy, PartialEq)]
enum Closing {
    /// A `goto` to the line behind it, not needed any more.
    Goes,
    /// It leaves the function.
    Stays,
    /// The end of the function, which a `return;` stands for in the loop.
    Returns,
}

fn step(body: &[String], own: &[String]) -> Option<Vec<String>> {
    let texts: Vec<String> = body.iter().map(|line| code(line)).collect();
    let lines = Lines::of(body, &texts)?;
    let mut skipped = None;
    (0..body.len()).find_map(|from| {
        let step = lines.goes(from, own)?;
        let (new, was) = moved(body, &step);
        let now: Vec<String> = new.iter().map(|line| code(line)).collect();
        let (before, after) = (lines.gotos(), Lines::of(&new, &now)?.gotos());
        let long = step.end - step.from > LONG;
        if after > before || after == before && !long || !same_order::same(body, &new, &was) {
            return None;
        }
        let skipped = skipped.get_or_insert_with(|| skipped_values(body));
        declared_above(new, skipped, own)
    })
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

/// The lines with the block at its new place, and the line each was.
fn moved(body: &[String], step: &Move) -> (Vec<String>, Vec<Option<usize>>) {
    let place = indent(&body[step.back]);
    let shifted = |at: usize| {
        let line = &body[at];
        let deeper = (place + 4 + indent(line)).saturating_sub(step.level);
        (
            format!("{}{}", " ".repeat(deeper), line.trim_start()),
            Some(at),
        )
    };
    let kept = |at: usize| (body[at].clone(), Some(at));
    let mut out: Vec<(String, Option<usize>)> = (0..step.to).map(kept).collect();
    if let Some(over) = &step.over {
        out.push((format!("{}{over}", " ".repeat(place + 4)), None));
    }
    let last = step.end + usize::from(step.closing != Closing::Goes);
    out.extend((step.from..last).map(shifted));
    if step.closing == Closing::Returns {
        out.push((format!("{}return;", " ".repeat(place + 4)), None));
    }
    out.extend((step.to..step.from).map(kept));
    out.extend((step.end + 1..body.len()).map(kept));
    // The label is one only as long as something goes to it.
    let back = code(&body[step.back]);
    if !(out.iter()).any(|(line, _)| jumps_to(&code(line)) == label(&back)) {
        out.retain(|(_, was)| *was != Some(step.back));
    }
    out.into_iter().unzip()
}

/// Move the blocks of loops back into them: see the module.
pub(super) fn apply(lines: &mut Vec<String>) {
    let Some(at) = declaration(lines) else {
        return;
    };
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return;
    };
    if end > MAX_LINES
        || code_behind(&lines[at + 2 + end..])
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
