//! What the conditions of the text say of its variables at a place in it:
//! the values one may have there, and which others it was computed from that
//! have not changed since.
//!
//! The text is read by its blocks. What a condition says holds in the arm it
//! leads to, behind an arm that leaves (`if (i > 7) return;`), and until a
//! line gives the variable another value. A loop forgets what it changes, a
//! label everything. What is found chooses between names for one address, and
//! is never what a value is computed by.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::operand;
use super::present::assignments;
use crate::decompile::SourceLine;

/// The most lines and block depth read.
const MAX_LINES: usize = 100_000;
const MAX_DEPTH: usize = 256;
/// The most variables a loop may count.
const MAX_COUNTED: usize = 64;

/// How a line that opens a block starts, but for a function's header.
const HEADS: [&str; 7] = ["if (", "}", "while (", "for (", "switch (", "do ", "else"];

/// What is known of a value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bounds {
    /// It is none below and none above.
    pub least: Option<i64>,
    pub most: Option<i64>,
    /// The code itself names it as one it may have: the constant a loop
    /// starts from or ends at, or a comparison leaves. That an unsigned
    /// value is not negative says nothing of the kind.
    pub from: Option<i64>,
    pub to: Option<i64>,
    /// Every value it is given is so many times another.
    pub multiple: Option<i64>,
}

impl Bounds {
    fn and(self, other: Bounds) -> Bounds {
        let tighter = |a: Option<i64>, b: Option<i64>, pick: fn(i64, i64) -> i64| match (a, b) {
            (Some(a), Some(b)) => Some(pick(a, b)),
            (a, b) => a.or(b),
        };
        Bounds {
            least: tighter(self.least, other.least, i64::max),
            most: tighter(self.most, other.most, i64::min),
            from: tighter(self.from, other.from, i64::max),
            to: tighter(self.to, other.to, i64::min),
            multiple: self.multiple.or(other.multiple),
        }
    }

    fn plus(self, by: i64) -> Bounds {
        let add = |value: Option<i64>| value.and_then(|value| value.checked_add(by));
        Bounds {
            least: add(self.least),
            most: add(self.most),
            from: add(self.from),
            to: add(self.to),
            multiple: self.multiple.filter(|of| by % of == 0),
        }
    }
}

/// What one comparison says of a variable.
#[derive(Debug, Clone, PartialEq)]
struct Known {
    name: String,
    bounds: Bounds,
    /// It is not this value.
    not: Option<i64>,
    /// The low bytes of the variable this is said of: 4 where the text
    /// compares `(uint32_t)v`, 8 for the variable as it is.
    bytes: u64,
}

/// `var`, computed from `from`, neither changed since.
#[derive(Debug, Clone, PartialEq)]
struct Link {
    name: String,
    from: Vec<String>,
    /// Where it was read from, where that is all it is: the variable that
    /// points there and the bytes behind.
    read: Option<(String, i64)>,
}

/// What a line may write in memory.
#[derive(Debug, Clone, PartialEq)]
enum Effect {
    /// Anything: a call, or a store that may be anywhere.
    Any,
    /// The function's own frame, whose address it hands out.
    Frame,
    /// From so many bytes behind a variable on.
    Behind(String, i64),
}

#[derive(Debug, Clone, Default)]
struct State {
    known: Vec<Known>,
    links: Vec<Link>,
}

/// The arms of an `if` so far.
#[derive(Debug, Default)]
struct Arms {
    /// What the conditions not met say, and the only one met.
    unmet: Vec<Known>,
    met: Vec<Known>,
    count: usize,
    /// What holds behind the arms, all but those that leave, and what those
    /// change.
    behind: Vec<Known>,
    leaving: bool,
    changed: HashSet<String>,
}

#[derive(Debug, Default)]
struct Block {
    state: State,
    arms: Option<Arms>,
    switch: bool,
    /// The last statement goes elsewhere.
    leaves: bool,
    changed: HashSet<String>,
}

/// Each line of a function's text with what is known where it starts.
#[derive(Debug, Clone, Default)]
pub(crate) struct Ranges {
    lines: HashMap<(String, Option<u64>), Option<Arc<State>>>,
    /// Of every value a variable gets, by where it counts from and to.
    counted: HashMap<String, Bounds>,
    /// What every value a variable gets is a multiple of, where that is more
    /// than 1.
    multiples: HashMap<String, i64>,
    /// The variables declared as signed integers.
    signed: HashSet<String>,
    /// The parameters nothing is assigned to.
    kept: HashSet<String>,
}

fn key(line: &SourceLine) -> (String, Option<u64>) {
    let at = line.source.as_ref().map(|source| source.address);
    (line.text.clone(), at)
}

fn trim(code: &str, mut from: usize, mut to: usize) -> (usize, usize) {
    loop {
        to = from + code[from..to].trim_end().len();
        from = to - code[from..to].trim_start().len();
        if code[from..to].starts_with('(')
            && matches!(
                operand::enclosing(code, from + 1, from + 1),
                Ok(Some((open, close))) if open == from && close + 1 == to
            )
        {
            from += 1;
            to -= 1;
        } else {
            return (from, to);
        }
    }
}

fn identifier(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// The names `code` mentions.
fn names(code: &str) -> impl Iterator<Item = &str> {
    code.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| identifier(word))
}

fn constant(code: &str, from: usize, to: usize) -> Option<i64> {
    let (from, to) = trim(code, from, to);
    let text = &code[from..to];
    if let Some(positive) = text.strip_prefix('-') {
        return i64::try_from(operand::number(positive)?).ok().map(|n| -n);
    }
    // More may be a negative number of 32 bits.
    let value = operand::number(text)?;
    (value < 0x8000_0000).then_some(value as i64)
}

/// The calls in `code`: where the parentheses of the arguments open and
/// close. What is not known to be a cast counts.
fn calls(code: &str) -> Vec<(usize, usize)> {
    let bytes = code.as_bytes();
    let mut opened: Vec<(usize, bool)> = Vec::new();
    let mut out = Vec::new();
    // The group that closed last, and whether it was a cast.
    let mut closed: Option<(usize, bool)> = None;
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'(' => {
                let before = code[..at].trim_end();
                let word = before
                    .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .next()
                    .unwrap_or("");
                let call = if before.ends_with(')') {
                    before.len() == at
                        && !matches!(closed, Some((end, true)) if end + 1 == before.len())
                } else {
                    before.ends_with([']', '>'])
                        || !word.is_empty()
                            && !crate::decompile::BIT_HELPERS.contains(&word)
                            && !matches!(
                                word,
                                "if" | "while" | "for" | "switch" | "return" | "sizeof"
                            )
                };
                opened.push((at, call));
            }
            b')' => {
                if let Some((open, call)) = opened.pop() {
                    if call {
                        out.push((open, at));
                    }
                    closed = Some((at, !call && cast(&code[open + 1..at])));
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether what stands in parentheses is a type.
fn cast(inside: &str) -> bool {
    let words = inside
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b' ' | b'*' | b':'));
    words
        && inside.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && (inside.ends_with('*')
            || operand::integer(inside).is_some()
            || inside.starts_with("struct ")
            || matches!(
                inside,
                "float" | "double" | "bool" | "uint128_t" | "int128_t"
            ))
}

/// The variable `text` is a place behind, and how many bytes: `*(T*)v`,
/// `*(T*)(v + 8)`, `*(T*)((uint64_t)v + 8)`, `v->field_8`.
fn behind(text: &str) -> Option<(&str, i64)> {
    if let Some((name, field)) = text.split_once("->field_") {
        let at = i64::from_str_radix(field, 16).ok()?;
        return identifier(name).then_some((name, at));
    }
    let rest = text.strip_prefix('*')?;
    let Some(rest) = rest.strip_prefix('(') else {
        return identifier(rest).then_some((rest, 0));
    };
    let (spelled, place) = rest.split_once(')')?;
    if !spelled.ends_with('*') || !cast(spelled) {
        return None;
    }
    if identifier(place) {
        return Some((place, 0));
    }
    let sum = place.strip_prefix('(')?.strip_suffix(')')?;
    let sum = sum.strip_prefix("(uint64_t)").unwrap_or(sum);
    let (name, by) = sum.split_once(' ')?;
    let by = by.strip_prefix("+ ").or(by.strip_prefix("- "))?;
    let value = constant(by, 0, by.len())?;
    let value = if sum.contains(" - ") { -value } else { value };
    identifier(name).then_some((name, value))
}

/// The places `code` gives a value to by `=`, `+=`, `++` and the like, and
/// None where one is not read.
fn stores(code: &str) -> Option<Vec<&str>> {
    let mut code = code.trim();
    for word in ["} else if", "if", "while", "} while", "switch"] {
        if code.starts_with(word) && code[word.len()..].starts_with(" (") {
            let (from, to) = condition(code, word)?;
            if !stores(&code[from..to])?.is_empty() {
                return None;
            }
            code = code[to + 1..].trim();
        }
    }
    let code = code.strip_prefix("return ").unwrap_or(code);
    if let Some((from, to)) = for_header(code) {
        let mut out = Vec::new();
        for part in code[from..to].split(';') {
            out.extend(stores(part)?);
        }
        return Some(out);
    }
    let code = code.trim_end_matches([';', '{']).trim_end();
    let mut out = Vec::new();
    let mut from = 0;
    for (at, _) in code.match_indices('=') {
        if at < from || code[at + 1..].starts_with('=') {
            continue;
        }
        let before = &code[from..at];
        let place = match before.as_bytes().last() {
            Some(b' ') => before,
            Some(b'=' | b'!') => continue,
            Some(b'<') if !before.ends_with("<<") => continue,
            Some(b'>') if !before.ends_with(">>") => continue,
            Some(_) => before.trim_end_matches(|c: char| "+-*/%&|^<>".contains(c)),
            None => return None,
        };
        out.push(place.trim());
        from = at + 1;
    }
    let rest = &code[from..];
    for step in ["++", "--"] {
        if let Some(at) = rest.find(step) {
            // Alone, and once.
            let place = rest.strip_suffix(step).or(rest.strip_prefix(step))?;
            if at != 0 && at + 2 != rest.len() || !out.is_empty() {
                return None;
            }
            out.push(place.trim());
        }
    }
    Some(out)
}

/// Whether `place` is a variable, given or declared: `v1`, `uint64_t *v1`.
fn variable(place: &str) -> Option<&str> {
    let mut words = place.split([' ', '*']).filter(|word| !word.is_empty());
    let named = place.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
    let last = place.rsplit([' ', '*']).next()?;
    (named && words.all(identifier)).then_some(last)
}

/// Whether the statement `code` goes elsewhere.
fn leaves(code: &str) -> bool {
    let word = |word: &str| {
        code.strip_prefix(word)
            .is_some_and(|rest| rest.starts_with([' ', ';']))
    };
    word("return") || word("break") || word("continue") || word("goto")
}

/// Where the condition behind `word` (`if`, `while`) of the line starts and
/// ends: what stands in its parentheses.
fn condition(code: &str, word: &str) -> Option<(usize, usize)> {
    let open = code.find(&format!("{word} ("))? + word.len() + 1;
    match operand::enclosing(code, open + 1, open + 1) {
        Ok(Some((found, close))) if found == open => Some((open + 1, close)),
        _ => None,
    }
}

/// The number `code[from..to]` is so many times something of:
/// `(uint64_t)v1 * 4`, `v1 << 2`. A constant is itself, and what is no
/// product 1.
fn factor(code: &str, from: usize, to: usize) -> i64 {
    if let Some(value) = constant(code, from, to) {
        return value;
    }
    let (from, to) = trim(code, from, to);
    let [operator] = &operand::operators(code, from, to)[..] else {
        return 1;
    };
    let Some(by) = constant(code, operator.end(), to) else {
        return 1;
    };
    match operator.text {
        "*" => by,
        "<<" if (0..32).contains(&by) => 1 << by,
        _ => 1,
    }
}

/// [`Ranges::multiples`].
fn multiples(codes: &[String], params: &[String], taken: &HashSet<&str>) -> HashMap<String, i64> {
    let mut found: HashMap<&str, i64> = HashMap::new();
    for code in codes {
        for (name, (from, to), combined) in assignments(code) {
            let (mut a, mut b) = (
                if combined {
                    1
                } else {
                    factor(code, from, to).abs()
                },
                found.get(name).copied().unwrap_or(0),
            );
            while b != 0 {
                (a, b) = (b, a % b);
            }
            found.insert(name, a);
        }
    }
    found
        .into_iter()
        .filter(|&(name, of)| {
            of > 1 && !taken.contains(name) && !params.iter().any(|param| param == name)
        })
        .map(|(name, of)| (name.to_owned(), of))
        .collect()
}

impl Ranges {
    /// Reads the text of a function whose parameters are `params`.
    pub(crate) fn read(function: &[SourceLine], params: &[String]) -> Ranges {
        if function.len() > MAX_LINES {
            return Ranges::default();
        }
        let Some(codes) = function
            .iter()
            .map(|line| operand::code(&line.text))
            .collect::<Option<Vec<String>>>()
        else {
            return Ranges::default();
        };
        let mut writes: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut taken: HashSet<&str> = HashSet::new();
        let mut out = Ranges::default();
        for (at, code) in codes.iter().enumerate() {
            for (name, ..) in assignments(code) {
                writes.entry(name).or_default().push(at);
            }
            // `&v1` may be written by anyone, `&v1->x` is another place.
            for (and, _) in code.match_indices('&') {
                let after = &code[and + 1..];
                let name = names(after).next().filter(|name| after.starts_with(name));
                let of = |name: &&str| !after[name.len()..].starts_with(['-', '.', '[']);
                taken.extend(name.filter(of).filter(|_| !code[..and].ends_with('&')));
            }
            // `int32_t v1, v2;`, `f(int a, uint64_t b)`.
            let mut before = "";
            for part in code
                .split([' ', '(', ',', ';'])
                .filter(|part| !part.is_empty())
            {
                // `(int)x` declares nothing.
                let part = part.trim_end_matches(')');
                if matches!(
                    before,
                    "int"
                        | "int8_t"
                        | "int16_t"
                        | "int32_t"
                        | "int64_t"
                        | "long"
                        | "short"
                        | "char"
                ) && identifier(part)
                {
                    out.signed.insert(part.to_owned());
                    let declares = code.trim_start().starts_with("int");
                    before = if declares && !code.contains('(') {
                        before
                    } else {
                        part
                    };
                } else {
                    before = part;
                }
            }
        }
        out.count(&codes, params, &taken);
        out.multiples = multiples(&codes, params, &taken);
        out.kept = (params.iter())
            .filter(|name| !writes.contains_key(name.as_str()) && !taken.contains(name.as_str()))
            .cloned()
            .collect();
        // Every use of the frame's address is of what lies there.
        let mut handed = false;
        for code in &codes {
            handed |= code.match_indices("rsp").any(|(at, _)| {
                let after = code[at + 3..].trim_start_matches(|c: char| {
                    c.is_ascii_hexdigit() || matches!(c, ' ' | '+' | '-' | 'x')
                });
                let read = code[..at].strip_suffix("*)(").and_then(|before| {
                    let (before, spelled) = before.rsplit_once('(')?;
                    let alone = before.strip_suffix('*')?;
                    Some(cast(spelled) && !alone.trim_end().ends_with('&'))
                });
                read != Some(true) || !after.starts_with(')')
            });
        }
        let mut effects = Vec::with_capacity(codes.len());
        for code in &codes {
            effects.push(out.effects(code, params, &taken, handed));
        }
        if out
            .blocks(function, &codes, &writes, &taken, &effects)
            .is_none()
        {
            out.lines.clear();
        }
        out
    }

    /// What the line `code` may write in memory. `handed`: the address of
    /// the frame goes elsewhere.
    fn effects(
        &self,
        code: &str,
        params: &[String],
        taken: &HashSet<&str>,
        handed: bool,
    ) -> Vec<Effect> {
        let code = code.trim();
        // The header is no call.
        if code.starts_with("extern ")
            || code.ends_with(") {") && !HEADS.iter().any(|head| code.starts_with(head))
        {
            return Vec::new();
        }
        let Some(places) = stores(code).filter(|_| calls(code).is_empty()) else {
            return vec![Effect::Any];
        };
        // `*(uint64_t*)(rsp + 8) = rbx;` keeps the caller's value, in a place
        // of the compiler's own.
        if let Some((place, value)) = code.split_once(" = ")
            && let Some(value) = value.strip_suffix(';')
            && matches!(behind(place), Some(("rsp", _)))
            && (matches!(
                value,
                "rbx" | "rbp" | "rsi" | "rdi" | "r12" | "r13" | "r14" | "r15"
            ) || (value.strip_prefix("xmm"))
                .and_then(|number| number.parse::<u8>().ok())
                .is_some_and(|number| (6..16).contains(&number)))
            && !params.iter().any(|param| param == value)
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        for place in places {
            if let Some(name) = variable(place) {
                let digits = name.strip_prefix('v').unwrap_or("");
                let own = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                    || name.starts_with("local_")
                    || params.iter().any(|param| param == name);
                if !own || taken.contains(name) {
                    out.push(Effect::Any);
                }
                continue;
            }
            match behind(place) {
                Some(("rsp", _)) if !handed => {}
                Some(("rsp", _)) => out.push(Effect::Frame),
                Some((name, by)) if by > 0 => out.push(Effect::Behind(name.to_owned(), by)),
                _ => out.push(Effect::Any),
            }
        }
        out
    }

    /// Whether `link` holds after `effect`: what it was read from is kept.
    fn stays(&self, link: &Link, effect: &Effect) -> bool {
        let Some((name, at)) = &link.read else {
            return false;
        };
        match effect {
            Effect::Any => false,
            Effect::Frame => self.kept.contains(name),
            // A pointer is 8 bytes at most.
            Effect::Behind(base, by) => base == name && *by >= at + 8,
        }
    }

    /// What is known in every run of the loop from line `at` to `end` of a
    /// variable that is `first` before it and that it counts: until the one
    /// line that counts, no more than the end tested behind that line, or
    /// before it.
    fn counts(
        &self,
        codes: &[String],
        depths: &[usize],
        (at, end): (usize, usize),
        line: usize,
        (name, first): (&str, i64),
    ) -> Option<Bounds> {
        let code = codes[line].trim();
        let [(given, (from, to), false)] = assignments(code)[..] else {
            return None;
        };
        let (of, by, _) = self.place(code, from, to)?;
        if given != name || of != name || by == 0 || !code.ends_with(';') {
            return None;
        }
        // In no loop within, and reached from the start of this alone.
        for (inner, code) in codes[at + 1..end].iter().enumerate() {
            let inner = at + 1 + inner;
            let code = code.trim();
            let depth = depths[inner];
            if code.ends_with(':') && identifier(&code[..code.len() - 1])
                || inner < line
                    && repeats(code)
                    && !codes[inner + 1..line]
                        .iter()
                        .zip(&depths[inner + 1..line])
                        .any(|(code, of)| *of == depth && code.trim().starts_with('}'))
            {
                return None;
            }
        }
        let reached = |not: i64| {
            let away = not.checked_sub(first)?;
            (away % by == 0 && away / by >= 0).then_some(not)
        };
        let ends = |known: &Known, tested: bool| -> Option<i64> {
            if let Some(not) = known.not {
                let last = reached(not)?;
                return if tested {
                    Some(last)
                } else {
                    (last != first).then(|| last.checked_sub(by)).flatten()
                };
            }
            let last = if by > 0 {
                known.bounds.most
            } else {
                known.bounds.least
            }?;
            // One more is counted where the test is before.
            if tested { None } else { Some(last) }
        };
        let tail = codes[end].trim();
        let mut last = None;
        if codes[at].trim() == "do {"
            && let Some((from, to)) = condition(tail, "while")
        {
            let known = self.comparisons(tail, from, to, true);
            let mut found = known.iter().filter(|known| known.name == name);
            last = found.find_map(|known| ends(known, false));
        }
        for before in at + 1..line {
            let code = codes[before].trim();
            if last.is_none()
                && depths[before] == depths[at] + 1
                && code.starts_with("if (")
                && let Some((from, to)) = condition(code, "if")
                && leaves(code[to + 1..].trim_start())
                && !code[to + 1..].trim_start().starts_with("continue")
            {
                let known = self.comparisons(code, from, to, false);
                let mut found = known.iter().filter(|known| known.name == name);
                last = found.find_map(|known| ends(known, true));
            }
        }
        let last = last?;
        Some(Bounds {
            least: Some(first.min(last)),
            most: Some(first.max(last)),
            ..Bounds::default()
        })
    }

    /// Follows the blocks; None where they are not read.
    fn blocks(
        &mut self,
        function: &[SourceLine],
        codes: &[String],
        writes: &HashMap<&str, Vec<usize>>,
        taken: &HashSet<&str>,
        effects: &[Vec<Effect>],
    ) -> Option<()> {
        // How many lines before each write memory.
        let mut writing = vec![0usize];
        for effects in effects {
            writing.push(writing[writing.len() - 1] + usize::from(!effects.is_empty()));
        }
        let mut depths = Vec::with_capacity(codes.len());
        // Where the block each line opens ends.
        let mut ends: HashMap<usize, usize> = HashMap::new();
        let mut open = Vec::new();
        for (at, code) in codes.iter().enumerate() {
            let code = code.trim();
            if code.starts_with('}') {
                ends.insert(open.pop()?, at);
            }
            depths.push(open.len());
            if code.ends_with('{') {
                open.push(at);
            }
            if open.len() > MAX_DEPTH {
                return None;
            }
        }
        if !open.is_empty() {
            return None;
        }
        let written = |name: &str, from: usize, to: usize| {
            writes.get(name).is_some_and(|lines| {
                let first = lines.partition_point(|line| *line < from);
                lines.get(first).is_some_and(|line| *line <= to)
            })
        };
        let mut stack = vec![Block::default()];
        let mut shared: Option<Arc<State>> = None;
        for (at, whole) in codes.iter().enumerate() {
            let code = whole.trim();
            let mut arms = None;
            if code.starts_with('}') {
                let closed = stack.pop()?;
                shared = None;
                let outer = stack.last_mut()?;
                outer.changed.extend(closed.changed.iter().cloned());
                if let Some(mut known) = closed.arms {
                    known.close(closed.leaves, closed.changed);
                    if code.starts_with("} else") {
                        arms = Some(known);
                    } else {
                        outer.state.known.extend(known.after());
                    }
                }
                outer.leaves = false;
            }
            let label = code.ends_with(':') && identifier(&code[..code.len() - 1]);
            let case = code.starts_with("case ") || code.starts_with("default:");
            if label || case {
                // Reached from elsewhere: a `case` from the head of the
                // `switch`, a label from anywhere.
                let from = match stack.iter().rposition(|block| block.switch) {
                    Some(at) if case => at,
                    _ => 0,
                };
                for block in &mut stack[from..] {
                    block.state = State::default();
                    if let Some(arms) = &mut block.arms {
                        arms.forget();
                    }
                }
                shared = None;
            }
            let opens = code.ends_with('{');
            let mut counted = Vec::new();
            if repeats(code) {
                let end = *ends.get(&at)?;
                let known = stack.iter().flat_map(|block| &block.state.known);
                for known in known.take(MAX_COUNTED) {
                    if let (Some(first), true) =
                        (known.bounds.least, known.bounds.least == known.bounds.most)
                        && let Some(lines) = writes.get(known.name.as_str())
                        && let from = lines.partition_point(|line| *line <= at)
                        && let Some(line) = lines.get(from).filter(|line| **line < end)
                        && lines.get(from + 1).is_none_or(|line| *line > end)
                        && let Some(bounds) = self.counts(
                            codes,
                            &depths,
                            (at, end),
                            *line,
                            (known.name.as_str(), first),
                        )
                    {
                        counted.push(Known {
                            name: known.name.clone(),
                            bounds,
                            not: None,
                            bytes: 8,
                        });
                    }
                }
                let writing = writing[end + 1] != writing[at];
                for block in &mut stack {
                    block.forget(&|name| written(name, at, end));
                    if writing {
                        block.state.links.clear();
                    }
                }
                shared = None;
            }
            let state = shared.get_or_insert_with(|| {
                let mut all = State::default();
                for block in &stack {
                    all.known.extend(block.state.known.iter().cloned());
                    all.links.extend(block.state.links.iter().cloned());
                }
                Arc::new(all)
            });
            // Two lines alike: what is known at both is not looked for.
            self.lines
                .entry(key(&function[at]))
                .and_modify(|known| *known = None)
                .or_insert_with(|| Some(Arc::clone(state)));
            // What the line changes, itself or through a pointer.
            let given = assignments(code);
            let gives = |name: &str| given.iter().any(|(given, ..)| *given == name);
            if !given.is_empty() || !effects[at].is_empty() {
                shared = None;
                for block in &mut stack {
                    block.forget(&gives);
                    block
                        .state
                        .links
                        .retain(|link| (effects[at].iter()).all(|effect| self.stays(link, effect)));
                }
                stack
                    .last_mut()?
                    .changed
                    .extend(given.iter().map(|(name, ..)| (*name).to_owned()));
            }
            let read = |known: Vec<Known>| -> Vec<Known> {
                known
                    .into_iter()
                    .filter(|known| !taken.contains(known.name.as_str()) && !gives(&known.name))
                    .collect()
            };
            if opens {
                shared = None;
                let mut block = Block {
                    switch: code.starts_with("switch ("),
                    ..Block::default()
                };
                if let Some((from, to)) =
                    condition(code, "if").filter(|_| code.starts_with("if (") || arms.is_some())
                {
                    let mut now = arms.unwrap_or_default();
                    let unmet = read(self.comparisons(code, from, to, false));
                    let met = read(self.comparisons(code, from, to, true));
                    block.state.known = now.unmet.clone();
                    block.state.known.extend(met.iter().cloned());
                    // Of the first condition alone.
                    now.met = if now.count == 0 { met } else { Vec::new() };
                    now.count += 1;
                    now.unmet.extend(unmet);
                    block.arms = Some(now);
                } else if let Some(mut now) = arms {
                    now.count += 1;
                    block.state.known = now.unmet.clone();
                    block.arms = Some(now);
                } else if let Some((from, to)) =
                    condition(code, "while").filter(|_| code.starts_with("while ("))
                {
                    block.state.known = read(self.comparisons(code, from, to, true));
                    block.state.known.extend(counted);
                } else if let Some((from, to)) = for_condition(code) {
                    // The header's own steps come before it is tested.
                    block.state.known = self.comparisons(code, from, to, true);
                    block
                        .state
                        .known
                        .retain(|known| !taken.contains(known.name.as_str()));
                    block.state.known.extend(counted);
                } else {
                    block.state.known = counted;
                }
                stack.push(block);
                continue;
            }
            let block = stack.last_mut()?;
            if code.is_empty() {
                continue;
            }
            block.leaves = leaves(code);
            if code.starts_with("if (")
                && let Some((from, to)) = condition(code, "if")
            {
                if leaves(code[to + 1..].trim_start()) {
                    let known = read(self.comparisons(code, from, to, false));
                    block.state.known.extend(known);
                    shared = None;
                }
            } else if let [(name, (from, to), false)] = given[..]
                && !taken.contains(name)
                && code.ends_with(';')
            {
                if let Some(value) = constant(code, from, to) {
                    let bounds = Bounds {
                        least: Some(value),
                        most: Some(value),
                        ..Bounds::default()
                    };
                    let name = name.to_owned();
                    let not = None;
                    block.state.known.push(Known {
                        name,
                        bounds,
                        not,
                        bytes: 8,
                    });
                    shared = None;
                }
                let read = behind(&code[from..to])
                    .filter(|(_, at)| code[from..to].contains("->field_") || *at == 0)
                    .map(|(name, at)| (name.to_owned(), at));
                let from: Vec<String> = names(&code[from..to])
                    .filter(|from| *from != name && !taken.contains(from))
                    .map(str::to_owned)
                    .collect();
                if !from.is_empty() && effects[at].is_empty() {
                    let name = name.to_owned();
                    block.state.links.push(Link { name, from, read });
                    shared = None;
                }
            }
        }
        (stack.len() == 1).then_some(())
    }

    /// Finds the variables that count: every value given is a constant, or
    /// one of them and a constant of one sign more.
    fn count(&mut self, codes: &[String], params: &[String], taken: &HashSet<&str>) {
        #[derive(Clone, Copy)]
        enum Given<'a> {
            Constant(i64),
            Added(&'a str, i64),
        }
        let mut given: HashMap<&str, Option<Vec<Given>>> = HashMap::new();
        for code in codes {
            for (name, (from, to), combined) in assignments(code) {
                let value = if combined {
                    None
                } else if let Some(value) = constant(code, from, to) {
                    Some(Given::Constant(value))
                } else {
                    self.place(code, from, to)
                        .map(|(from, by, _)| Given::Added(from, by))
                };
                let values = given.entry(name).or_insert_with(|| Some(Vec::new()));
                match (values.as_mut(), value) {
                    (Some(values), Some(value)) => values.push(value),
                    _ => *values = None,
                }
            }
        }
        for name in params
            .iter()
            .map(String::as_str)
            .chain(taken.iter().copied())
        {
            given.insert(name, None);
        }
        // The least of a variable that only goes up, `sign` 1, or the
        // greatest of one that only goes down, all times `sign`.
        fn start<'a>(
            name: &'a str,
            sign: i64,
            given: &HashMap<&'a str, Option<Vec<Given<'a>>>>,
            passed: &mut Vec<&'a str>,
            steps: &mut usize,
        ) -> Option<i64> {
            if passed.contains(&name) {
                return Some(i64::MAX);
            }
            *steps += 1;
            if passed.len() > 8 || *steps > 64 {
                return None;
            }
            passed.push(name);
            let mut least = i64::MAX;
            for value in given.get(name)?.as_ref()? {
                least = least.min(match *value {
                    Given::Constant(value) => value * sign,
                    Given::Added(from, by) if by * sign >= 0 => {
                        start(from, sign, given, passed, steps)?.saturating_add(by * sign)
                    }
                    Given::Added(..) => return None,
                });
            }
            passed.pop();
            Some(least)
        }
        // The constants the loops end at.
        let mut ends: Vec<Known> = Vec::new();
        for code in codes {
            let code = code.trim();
            let (span, met) = if code.starts_with("if (") {
                let span = condition(code, "if")
                    .filter(|(_, to)| code[to + 1..].trim_start().starts_with("break;"));
                (span, false)
            } else if code.starts_with("for (") {
                (for_condition(code), true)
            } else if code.starts_with("while (") || code.starts_with("} while (") {
                (condition(code, "while"), true)
            } else {
                (None, false)
            };
            if let Some((from, to)) = span {
                ends.extend(self.comparisons(code, from, to, met));
            }
        }
        for &name in given.keys() {
            for sign in [1, -1] {
                let Some(first) = start(name, sign, &given, &mut Vec::new(), &mut 0)
                    .filter(|first| *first != i64::MAX)
                    .map(|first| first * sign)
                else {
                    continue;
                };
                let steps = given[name]
                    .iter()
                    .flatten()
                    .any(|value| matches!(value, Given::Added(_, by) if *by != 0));
                // A copy of it is compared with the end too.
                let copy = |other: &str| {
                    other == name
                        || matches!(given.get(other), Some(Some(values)) if matches!(
                            values[..], [Given::Added(from, 0)] if from == name
                        ))
                };
                let last = ends
                    .iter()
                    .filter(|_| steps)
                    .filter(|end| copy(&end.name))
                    .filter_map(|end| match end.not {
                        Some(not) => not.checked_sub(sign),
                        None if sign == 1 => end.bounds.to,
                        None => end.bounds.from,
                    })
                    .filter(|last| last * sign >= first * sign)
                    .min_by_key(|last| last * sign);
                let bounds = self.counted.entry(name.to_owned()).or_default();
                // That it ends there is not proven: another loop may go on.
                let found = match sign {
                    1 => Bounds {
                        least: Some(first),
                        from: Some(first),
                        to: last,
                        ..Bounds::default()
                    },
                    _ => Bounds {
                        most: Some(first),
                        to: Some(first),
                        from: last,
                        ..Bounds::default()
                    },
                };
                *bounds = bounds.and(found);
            }
        }
    }

    /// The variable `code[from..to]` is, with what is added and whether the
    /// value is taken as a signed one.
    fn place<'c>(&self, code: &'c str, from: usize, to: usize) -> Option<(&'c str, i64, bool)> {
        let (from, to) = trim(code, from, to);
        let text = &code[from..to];
        if identifier(text) {
            return Some((text, 0, self.signed.contains(text)));
        }
        match operand::operators(code, from, to)[..] {
            [] => {
                let (cast, _) = text.strip_prefix('(')?.split_once(')')?;
                // Fewer bytes hold another value.
                operand::integer(cast).filter(|bytes| *bytes >= 4)?;
                let (name, by, _) = self.place(code, from + cast.len() + 2, to)?;
                Some((name, by, cast.starts_with("int")))
            }
            [ref operator] if matches!(operator.text, "+" | "-") => {
                let (name, by, signed) = self.place(code, from, operator.at)?;
                let more = constant(code, operator.end(), to)?;
                let more = if operator.text == "-" { -more } else { more };
                // `v1 - 8u` is unsigned whatever `v1` is.
                let signed = signed && !code[operator.end()..to].trim_end().ends_with('u');
                Some((name, by.checked_add(more)?, signed))
            }
            _ => None,
        }
    }

    /// What the condition `code[from..to]` says where it is `met`, or is
    /// not.
    fn comparisons(&self, code: &str, from: usize, to: usize, met: bool) -> Vec<Known> {
        let (from, to) = trim(code, from, to);
        if code[from..to].starts_with('!') && operand::operators(code, from, to).is_empty() {
            return self.comparisons(code, from + 1, to, !met);
        }
        let operators = operand::operators(code, from, to);
        let Some(lowest) = operators.iter().map(|operator| operator.precedence()).min() else {
            return Vec::new();
        };
        if lowest == if met { operand::BOTH } else { operand::EITHER } {
            let mut out = Vec::new();
            let mut at = from;
            for operator in operators.iter().filter(|one| one.precedence() == lowest) {
                out.extend(self.comparisons(code, at, operator.at, met));
                at = operator.end();
            }
            out.extend(self.comparisons(code, at, to, met));
            return out;
        }
        let mut relations = operators.iter().filter(|operator| {
            matches!(operator.precedence(), operand::RELATION | operand::EQUALITY)
        });
        let (Some(relation), None) = (relations.next(), relations.next()) else {
            return Vec::new();
        };
        if !matches!(lowest, operand::RELATION | operand::EQUALITY) {
            return Vec::new();
        }
        let (left, right) = ((from, relation.at), (relation.end(), to));
        let (place, value, turned) = if let Some(value) = constant(code, right.0, right.1) {
            (left, value, false)
        } else if let Some(value) = constant(code, left.0, left.1) {
            (right, value, true)
        } else {
            return Vec::new();
        };
        let Some((name, by, signed)) = self.place(code, place.0, place.1) else {
            return Vec::new();
        };
        let other = if turned { left } else { right };
        let signed = signed && !code[other.0..other.1].trim_end().ends_with('u');
        let text = match (relation.text, turned) {
            ("<", true) => ">",
            (">", true) => "<",
            ("<=", true) => ">=",
            (">=", true) => "<=",
            (text, _) => text,
        };
        let text = match (text, met) {
            (text, true) => text,
            ("<", false) => ">=",
            (">", false) => "<=",
            ("<=", false) => ">",
            (">=", false) => "<",
            ("==", false) => "!=",
            _ => "==",
        };
        let mut not = None;
        let up = |value: i64| Bounds {
            to: Some(value),
            most: Some(value),
            least: (!signed).then_some(0),
            // `i - 8 <= 7` starts at 8.
            from: (!signed && by != 0).then_some(0),
            multiple: None,
        };
        let down = |value: i64| Bounds {
            from: Some(value),
            // An unsigned value may be a negative number.
            least: signed.then_some(value),
            ..Bounds::default()
        };
        let bounds = match text {
            "<" => up(value - 1),
            "<=" => up(value),
            ">" if signed || by == 0 => down(value + 1),
            ">=" if signed || by == 0 => down(value),
            "==" => Bounds {
                least: Some(value),
                most: Some(value),
                from: Some(value),
                to: Some(value),
                multiple: None,
            },
            "!=" => {
                not = value.checked_sub(by);
                Bounds::default()
            }
            _ => return Vec::new(),
        };
        vec![Known {
            name: name.to_owned(),
            bounds: bounds.plus(-by),
            not,
            bytes: match code[place.0..place.1].contains("int32_t)") {
                true => 4,
                false => 8,
            },
        }]
    }

    /// What the conditions on the line itself say at `at`: those before in a
    /// chain of `&&` or `||`, that of a `?`, and that of `if (c) x;`.
    fn on_line(&self, code: &str, at: usize) -> Vec<Known> {
        let mut out = Vec::new();
        let lead = code.len() - code.trim_start().len();
        if code[lead..].starts_with("if (")
            && let Some((from, to)) = condition(code, "if")
            && at > to
        {
            out.extend(self.comparisons(code, from, to, true));
        }
        let (mut start, mut end) = (at, at);
        loop {
            let (from, to) = match operand::enclosing(code, start, end) {
                Ok(Some((open, close))) => (open + 1, close),
                Ok(None) => (lead, code.len()),
                Err(()) => return out,
            };
            let operators = operand::operators(code, from, to);
            // The operand the place is in, between commas.
            let comma = |operator: &&operand::Operator| operator.precedence() <= operand::ASSIGN;
            let first = (operators.iter().filter(comma))
                .filter(|operator| operator.at < at)
                .map(|operator| operator.end())
                .max()
                .unwrap_or(from);
            let last = (operators.iter().filter(comma))
                .filter(|operator| operator.at > at)
                .map(|operator| operator.at)
                .min()
                .unwrap_or(to);
            let inside: Vec<_> = operators
                .iter()
                .filter(|operator| first <= operator.at && operator.at < last)
                .collect();
            let chosen: Vec<_> = inside
                .iter()
                .filter(|operator| operator.precedence() == operand::CONDITION)
                .collect();
            let first = first
                + if code[first..].starts_with("return ") {
                    7
                } else {
                    0
                };
            if let [question, colon] = chosen[..]
                && question.text == "?"
                && at > question.at
            {
                out.extend(self.comparisons(code, first, question.at, at < colon.at));
            } else if chosen.is_empty() {
                for (precedence, met) in [(operand::BOTH, true), (operand::EITHER, false)] {
                    let mut chain = inside
                        .iter()
                        .filter(|operator| operator.precedence() <= operand::BOTH);
                    if !chain.all(|operator| operator.precedence() == precedence) {
                        continue;
                    }
                    let mut before = first;
                    for operator in inside.iter().filter(|one| one.precedence() == precedence) {
                        if operator.at > at {
                            break;
                        }
                        out.extend(self.comparisons(code, before, operator.at, met));
                        before = operator.end();
                    }
                }
            }
            if from == lead && to == code.len() {
                return out;
            }
            (start, end) = (from - 1, to + 1);
        }
    }

    /// The state where the line of that text and address starts.
    fn state(&self, (text, address): (&str, Option<u64>)) -> Option<&State> {
        self.lines.get(&(text.to_owned(), address))?.as_deref()
    }

    /// What is known of the value `term` where it stands at `at` of the line.
    pub(crate) fn bounds(&self, line: (&str, Option<u64>), at: usize, term: &str) -> Bounds {
        let Some(code) = operand::code(line.0) else {
            return Bounds::default();
        };
        let (from, to) = trim(term, 0, term.len());
        // `i & 15`.
        if let [operator] = &operand::operators(term, from, to)[..]
            && operator.text == "&"
            && let Some(mask) = constant(term, operator.end(), to)
            && mask >= 0
        {
            return Bounds {
                least: Some(0),
                most: Some(mask),
                to: Some(mask),
                ..Bounds::default()
            };
        }
        let Some((name, by, _)) = self.place(term, from, to) else {
            return Bounds::default();
        };
        let mut known = self.on_line(&code, at);
        if let Some(state) = self.state(line) {
            known.extend(state.known.iter().cloned());
        }
        known.retain(|known| known.name == name);
        let mut bounds = self.counted.get(name).copied().unwrap_or_default();
        for known in &known {
            bounds = bounds.and(known.bounds);
        }
        // `i != 0`.
        for not in known.iter().filter_map(|known| known.not) {
            for low in [&mut bounds.least, &mut bounds.from] {
                *low = low.map(|low| low + i64::from(low == not));
            }
            for high in [&mut bounds.most, &mut bounds.to] {
                *high = high.map(|high| high - i64::from(high == not));
            }
        }
        bounds.multiple = self.multiples.get(name).copied();
        bounds.plus(by)
    }

    /// The least and the greatest value `term` can have where it stands at
    /// `at` of the line, as a number of 64 bits, where the text proves both.
    /// `bytes` gives the bytes of a variable's integer type.
    ///
    /// Unlike [`Ranges::bounds`] this is a proof: a comparison of a part of
    /// the variable says nothing of the whole, a type of 1 or 2 bytes bounds
    /// what is converted to it, and what a loop only seems to end at bounds
    /// nothing.
    pub(crate) fn limits(
        &self,
        line: (&str, Option<u64>),
        at: usize,
        term: &str,
        bytes: &dyn Fn(&str) -> Option<u64>,
    ) -> Option<(i64, i64)> {
        let code = operand::code(line.0)?;
        let mut known = self.on_line(&code, at);
        if let Some(state) = self.state(line) {
            known.extend(state.known.iter().cloned());
        }
        self.extremes(term, 0, term.len(), 8, &known, bytes, 0)
    }

    /// [`Ranges::limits`] of `term[from..to]`, of which the low `low` bytes
    /// are used.
    #[allow(clippy::too_many_arguments)]
    fn extremes(
        &self,
        term: &str,
        from: usize,
        to: usize,
        low: u64,
        known: &[Known],
        bytes: &dyn Fn(&str) -> Option<u64>,
        depth: usize,
    ) -> Option<(i64, i64)> {
        if depth > 16 {
            return None;
        }
        let (from, to) = trim(term, from, to);
        if from >= to {
            return None;
        }
        if let Some(value) = constant(term, from, to) {
            return Some((value, value));
        }
        let text = &term[from..to];
        let of = |from, to, low| self.extremes(term, from, to, low, known, bytes, depth + 1);
        // What an unsigned conversion or variable of so many bytes holds.
        let holds = |bytes: u64, signed: bool| match (bytes, signed) {
            (1, false) => Some((0, 0xff)),
            (2, false) => Some((0, 0xffff)),
            (4, false) => Some((0, 0xffff_ffff)),
            (1, true) => Some((-0x80, 0x7f)),
            (2, true) => Some((-0x8000, 0x7fff)),
            (4, true) => Some((-0x8000_0000, 0x7fff_ffff)),
            _ => None,
        };
        let operators = operand::operators(term, from, to);
        let Some(lowest) = operators.iter().map(|operator| operator.precedence()).min() else {
            if text.starts_with('!') {
                return Some((0, 1));
            }
            if identifier(text) {
                let declared = bytes(text)?;
                let used = low.min(declared);
                let mut bounds = self.counted.get(text).copied().unwrap_or_default();
                for known in known.iter().filter(|known| known.name == text) {
                    if known.bytes >= used {
                        bounds = bounds.and(known.bounds);
                    }
                }
                let own = holds(declared, self.signed.contains(text));
                let least = bounds.least.max(own.map(|own| own.0));
                let most = match (bounds.most, own) {
                    (Some(most), Some(own)) => Some(most.min(own.1)),
                    (most, own) => most.or(own.map(|own| own.1)),
                };
                return Some((least?, most?)).filter(|(least, most)| least <= most);
            }
            let (cast, _) = text.strip_prefix('(')?.split_once(')')?;
            let converted = operand::integer(cast)?;
            let own = holds(converted, cast.starts_with("int"));
            let inner = of(from + cast.len() + 2, to, low.min(converted));
            return match (inner, own) {
                (inner, None) => inner,
                (Some(inner), Some(own)) if own.0 <= inner.0 && inner.1 <= own.1 => Some(inner),
                (_, own) => own,
            };
        };
        if matches!(lowest, operand::RELATION | operand::EQUALITY)
            || matches!(lowest, operand::BOTH | operand::EITHER)
        {
            return Some((0, 1));
        }
        if lowest == operand::CONDITION {
            let mut chosen =
                (operators.iter()).filter(|operator| operator.precedence() == operand::CONDITION);
            let (question, colon) = (chosen.next()?, chosen.next()?);
            if chosen.next().is_some() || question.text != "?" || colon.text != ":" {
                return None;
            }
            let (one, other) = (
                of(question.end(), colon.at, low)?,
                of(colon.end(), to, low)?,
            );
            return Some((one.0.min(other.0), one.1.max(other.1)));
        }
        // One operator, and a constant.
        let last = (operators.iter().rev()).find(|operator| operator.precedence() == lowest)?;
        let by = constant(term, last.end(), to).filter(|by| *by >= 0)?;
        // The result is computed in 4 bytes or 8: one below 0 may be read as
        // a large one, and one past 32 bits be cut.
        let kept = |(least, most): (i64, i64)| {
            (least >= 0 && most <= 0x7fff_ffff).then_some((least, most))
        };
        let left = (from, last.at);
        // `v + 1` of a `uint32_t v` is computed in 32 bits, without a sign.
        let wraps = || {
            let (from, end) = trim(term, left.0, left.1);
            let (name, by) = (&term[from..end], term[last.end()..to].trim());
            (identifier(name)
                && bytes(name) == Some(4)
                && (by.ends_with('u') || !self.signed.contains(name))
                && by
                    .trim_end_matches('u')
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() || byte == b'x'))
            .then_some((0, 0xffff_ffff))
        };
        let computed = |by: &dyn Fn(i64) -> Option<i64>| {
            let (least, most) = of(left.0, left.1, 8)?;
            kept((by(least)?, by(most)?))
        };
        match last.text {
            "&" => Some((0, by)),
            "+" => computed(&|value| value.checked_add(by)).or_else(wraps),
            "-" => computed(&|value| value.checked_sub(by)).or_else(wraps),
            "*" => computed(&|value| value.checked_mul(by)).or_else(wraps),
            ">>" if by < 64 => {
                let (least, most) = of(left.0, left.1, 8)?;
                (least >= 0).then_some((least >> by, most >> by))
            }
            "%" if by > 0 => {
                let (least, most) = of(left.0, left.1, 8)?;
                (least >= 0).then_some((0, most.min(by - 1)))
            }
            _ => None,
        }
    }

    /// Whether `name` was computed from `from`, and neither they nor what
    /// was read there can have changed when the call at `at` of the line is
    /// made: on every way there, and by nothing else on the line.
    pub(crate) fn holds(
        &self,
        line: (&str, Option<u64>),
        at: usize,
        name: &str,
        from: &str,
    ) -> bool {
        let Some(code) = operand::code(line.0) else {
            return false;
        };
        // One it is an argument of is made later.
        let inner = |(open, close): &(usize, usize)| *open < at && at < *close;
        let own = operand::enclosing(&code, at + 1, at + 1);
        let Ok(Some((_, own))) = own else {
            return false;
        };
        let alone = calls(&code)
            .iter()
            .all(|call| call.0 == own + 1 || inner(call) || later(&code, at, call.0));
        alone
            && self.state(line).is_some_and(|state| {
                state
                    .links
                    .iter()
                    .any(|link| link.name == name && link.from.iter().any(|one| one == from))
            })
    }
}

/// Whether what is at `at` is done before what is at `then`: to the left of
/// the `&&`, `||` or `?` between them, or in the condition of the `if` whose
/// statement the other is in.
fn later(code: &str, at: usize, then: usize) -> bool {
    if code.trim_start().starts_with("if (")
        && condition(code, "if").is_some_and(|(from, to)| (from..to).contains(&at) && then >= to)
    {
        return true;
    }
    let (mut start, mut end) = (at, at);
    loop {
        let (from, to) = match operand::enclosing(code, start, end) {
            Ok(Some((open, close))) => (open + 1, close),
            Ok(None) => (0, code.len()),
            Err(()) => return false,
        };
        if then < from || then <= at {
            return false;
        }
        if then < to {
            return operand::operators(code, from, to).iter().any(|operator| {
                matches!(operator.text, "&&" | "||" | "?") && at < operator.at && operator.at < then
            });
        }
        (start, end) = (from - 1, to + 1);
    }
}

/// Whether the line opens a loop.
fn repeats(code: &str) -> bool {
    code.ends_with('{')
        && ["while (", "for (", "do "]
            .iter()
            .any(|head| code.starts_with(head))
}

/// Where the three parts of `for (a; b; c) {` start and end.
fn for_header(code: &str) -> Option<(usize, usize)> {
    condition(code, "for").filter(|_| code.starts_with("for ("))
}

/// Where the condition of `for (a; b; c) {` starts and ends.
fn for_condition(code: &str) -> Option<(usize, usize)> {
    let (from, to) = for_header(code)?;
    let mut parts = code[from..to].match_indices(';').map(|(at, _)| from + at);
    match (parts.next(), parts.next(), parts.next()) {
        (Some(first), Some(second), None) => Some((first + 1, second)),
        _ => None,
    }
}

impl Arms {
    fn close(&mut self, leaves: bool, changed: HashSet<String>) {
        if self.count == 1 || self.leaving {
            self.leaving = leaves;
            if leaves {
                self.behind = self.unmet.clone();
            }
        }
        // `if (i < 8) {...} else return;`
        if self.count == 2 && leaves && self.behind.is_empty() {
            self.behind = std::mem::take(&mut self.met);
        }
        if !leaves {
            self.changed.extend(changed);
        }
    }

    fn after(self) -> impl Iterator<Item = Known> {
        let changed = self.changed;
        self.behind
            .into_iter()
            .filter(move |known| !changed.contains(&known.name))
    }

    fn forget(&mut self) {
        self.unmet.clear();
        self.met.clear();
        self.behind.clear();
        self.leaving = false;
        self.count = 9;
    }
}

impl Block {
    fn forget(&mut self, name: &dyn Fn(&str) -> bool) {
        self.state.known.retain(|known| !name(&known.name));
        self.state
            .links
            .retain(|link| !name(&link.name) && !link.from.iter().any(|from| name(from)));
    }
}

#[cfg(test)]
#[path = "ranges_tests.rs"]
mod tests;
