//! What a call gives, in the one statement that reads it (the readable view).
//!
//! `uint32_t v1 = count(p); if (v1 == 0) {` is `if (count(p) == 0) {`.
//!
//! The reader is the next line and computes the value whatever a condition
//! in it says, so the call runs as often as before. C orders the operands of
//! few operators: the reader may read only what the call cannot change, which
//! is numbers, addresses, and parameters and variables of the function whose
//! address nothing takes ([`Reader::still`]). Another call is only one that is
//! given the value, by the name of a function ([`Known::functions`]) or an
//! intrinsic, or through such a variable, and a store only the one the statement ends with, to a
//! place found without a read of memory.
//!
//! The variable also converted what the call gives. The cast that does the
//! same stands before the call, but where the callee is known to return that
//! type ([`Results`]) or the reader gets the same number without it
//! ([`conversion`]).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::chosen::{
    Shown, Types, declaration_of, has_assignment, indent, named, spelled, type_name,
};
use super::fold_loads::HARMLESS;
use super::guesses::{closing, code_ranges, ident_byte, identifier_places};
use super::scan::Scan;
use super::truth::{Bools, header, is_bool, masked, opening};

/// No reader gets longer than this, its indentation aside.
const LONGEST: usize = 120;

/// What the callees of a text return, as the type layer knows it: the type by
/// the name the text calls them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Results(pub BTreeMap<String, String>);

/// The key of the type layer's object that holds the [`Results`].
pub const RESULTS: &str = "results";

impl Results {
    pub fn to_json(&self) -> Value {
        json!(self.0)
    }

    pub fn from_json(value: &Value) -> Self {
        let types = value.as_object().into_iter().flatten();
        Self(
            types
                .filter_map(|(name, ty)| Some((name.clone(), ty.as_str()?.to_owned())))
                .collect(),
        )
    }
}

/// What is known of the callees of a text.
#[derive(Clone, Copy)]
pub(super) struct Known<'a> {
    pub results: &'a Results,
    pub bools: &'a Bools,
    /// What the text calls functions of the image and imports. Any other
    /// callee may be a pointer that the call in its argument sets.
    pub functions: &'a BTreeSet<String>,
}

/// Puts calls whose value only the next statement reads into it, and says
/// whether there was one: a later round may find more. Not where the variable
/// is one of `kept`: a name of the program's waits for it.
///
/// Lines that stay part any two readers a round changes, for a `LineTrace`
/// follows a value by its words, and two calls beside each other may share
/// theirs.
pub(super) fn round(lines: &mut Vec<String>, known: Known, kept: impl Fn(&str) -> bool) -> bool {
    let Some(header) = header(lines) else {
        return false;
    };
    let mut at = header + 1;
    let mut found = false;
    while at + 1 < lines.len() {
        if let Some(line) = read_next(lines, header, at, known, &kept) {
            lines[at + 1] = line;
            lines.remove(at);
            found = true;
            at += 1;
        }
        at += 1;
    }
    found
}

/// The line after `at` with the call of the line `at` in it.
fn read_next(
    lines: &[String],
    header: usize,
    at: usize,
    known: Known,
    kept: impl Fn(&str) -> bool,
) -> Option<String> {
    let (line, next) = (&lines[at], &lines[at + 1]);
    let text = line.trim_start().strip_suffix(';')?;
    let (left, value) = text.split_once(" = ")?;
    let start = left.rfind([' ', '*'])? + 1;
    let name = &left[start..];
    if !value.contains('(')
        || !name.starts_with('v')
        || !super::literals::generated_name(name)
        || kept(name)
        || indent(next) != indent(line)
        || named(next, name) != 1
        || lines.iter().map(|line| named(line, name)).sum::<usize>() != 2
        || value.contains("//")
        || value.contains("gives nothing")
    {
        return None;
    }
    let target = spelled(&declaration_of(left, name)?)?;
    let call = Call::of(value)?;
    let gives = call.gives(known.results, known.bools);
    let reader = Reader::of(lines, header, next, name, known.functions)?;
    // `(T *)f(x)->a` casts the member.
    if call.cast.is_some() && reader.through() || !reader.reads_first() {
        return None;
    }
    let cast = match conversion(&target, gives.as_ref(), &reader)? {
        true => format!("({})", spelling(left, name)?),
        false => String::new(),
    };
    let (before, after) = (&next[..reader.place], &next[reader.place + name.len()..]);
    let new = format!("{before}{cast}{value}{after}");
    // The text is the same with and without that note.
    let shown = super::maybe_more::cut(&new);
    let length = shown.as_ref().unwrap_or(&new).len() - indent(&new);
    (length <= LONGEST).then_some(new)
}

/// The type `left` declares `name` with, as a cast spells it.
fn spelling(left: &str, name: &str) -> Option<String> {
    let ty = declaration_of(left, name)?;
    let base = ty.trim_end_matches(['*', ' ']);
    let stars = ty.matches('*').count();
    Some(match stars {
        0 => base.to_owned(),
        _ => format!("{base} {}", "*".repeat(stars)),
    })
}

/// A value that is one call and nothing else, but for a cast before it.
struct Call<'t> {
    /// The type of the cast.
    cast: Option<&'t str>,
    /// The call without the cast and without a comment behind it.
    text: &'t str,
    /// Where its arguments open.
    open: usize,
}

impl<'t> Call<'t> {
    fn of(value: &'t str) -> Option<Self> {
        let code = String::from_utf8(masked(value)).ok()?;
        let scan = Scan::of(value);
        // An assignment in an argument is one the reader may see.
        if has_assignment(&code) || code.contains([';', '{', '}']) || scan.calls(&[]).is_none() {
            return None;
        }
        let end = code.trim_end().len();
        let (mut from, mut cast) = (0, None);
        if code.starts_with('(') {
            let close = closing(value, 0, &code_ranges(value))?;
            if type_name(&value[1..close]) {
                cast = Some(&value[1..close]);
                from = close + 1;
            }
        }
        let text = &value[from..end];
        let code = &code[from..end];
        // Nothing but one operand: a space outside every bracket parts two.
        let mut depth = 0usize;
        let mut open = None;
        for (at, byte) in code.bytes().enumerate() {
            match byte {
                b'(' | b'[' => {
                    if depth == 0 {
                        open = Some(at);
                    }
                    depth += 1;
                }
                b')' | b']' => depth = depth.checked_sub(1)?,
                b' ' if depth == 0 => return None,
                _ => {}
            }
        }
        let open = open.filter(|_| depth == 0 && code.ends_with(')'))?;
        let first = code.bytes().next()?;
        let name = code[..open].trim_start_matches(['(', '*']);
        // `__result_xmm0()` reads what the last call left; the rest compute.
        if !(ident_byte(first) || first == b'(')
            || ["__result", "__handed", "__continue", "_mm"]
                .iter()
                .any(|start| name.starts_with(start))
            || HARMLESS.contains(&name)
            || !scan.lists().contains(&(from + open))
        {
            return None;
        }
        Some(Call { cast, text, open })
    }

    /// The type of the value, where it is known.
    fn gives(&self, results: &Results, bools: &Bools) -> Option<Shown> {
        if let Some(cast) = self.cast {
            return spelled(cast);
        }
        if is_bool(self.text, bools) {
            return spelled("bool");
        }
        let ty = results.0.get(&self.text[..self.open])?;
        Some(spelled(ty).unwrap_or_else(|| Shown::Other(ty.clone())))
    }
}

/// The statement that reads the variable.
struct Reader<'t> {
    lines: &'t [String],
    functions: &'t BTreeSet<String>,
    header: usize,
    line: &'t str,
    /// The line with its comments blank and its literals filled.
    code: String,
    /// Where the variable stands, and where its name ends.
    place: usize,
    end: usize,
    /// What is computed with the variable: a condition, or what a statement
    /// assigns, returns or calls.
    region: std::ops::Range<usize>,
    /// Whether the region is the condition of an `if`.
    condition: bool,
    /// What the statement assigns to, or `return`.
    target: Option<&'t str>,
    /// Where a list of arguments opens whose call takes the value.
    lists: Vec<usize>,
}

impl<'t> Reader<'t> {
    fn of(
        lines: &'t [String],
        header: usize,
        line: &'t str,
        name: &str,
        functions: &'t BTreeSet<String>,
    ) -> Option<Self> {
        let code = String::from_utf8(masked(line)).ok()?;
        let &[place] = &identifier_places(line, name, &code_ranges(line))[..] else {
            return None;
        };
        let start = indent(line);
        let statement = &code[start..];
        let mut reader = Reader {
            lines,
            functions,
            header,
            place,
            end: place + name.len(),
            region: 0..0,
            condition: false,
            target: None,
            lists: Vec::new(),
            line,
            code: code.clone(),
        };
        let head = ["if (", "switch ("]
            .iter()
            .find(|word| statement.starts_with(**word));
        if let Some(word) = head {
            let open = start + word.len() - 1;
            reader.region = open + 1..closing(line, open, &code_ranges(line))?;
            reader.condition = *word == "if (";
        } else {
            let first = statement.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
            let first = first.into_iter().next()?;
            let keywords = [
                "case", "default", "do", "else", "extern", "for", "goto", "static", "while",
            ];
            let body = statement.trim_end().strip_suffix(';')?;
            if keywords.contains(&first)
                || body.contains([';', '{', '}'])
                || statement[first.len()..].starts_with(':')
                    && !statement[first.len()..].starts_with("::")
            {
                return None;
            }
            let end = start + body.len();
            reader.region = start..end;
            if first == "return" {
                reader.region.start += first.len();
                reader.target = Some(&line[start..reader.region.start]);
            } else if let Some(equals) = body.find(" = ") {
                let target = &line[start..start + equals];
                if !reader.settled(&code[start..start + equals]) {
                    return None;
                }
                reader.target = Some(target);
                reader.region.start += equals + 3;
            }
        }
        let inside = reader.region.start <= place && place < reader.region.end;
        if !inside || has_assignment(&code[reader.region.clone()]) {
            return None;
        }
        reader.calls(line)?;
        Some(reader)
    }

    /// Finds the calls that take the value. None where the region calls
    /// something else, or a callee is no function's name and no variable the
    /// call cannot change.
    fn calls(&mut self, line: &str) -> Option<()> {
        let later = self.later();
        for call in Scan::of(line).calls(&HARMLESS)? {
            if !self.region.contains(&call.start) || later.contains(&call.start) {
                continue;
            }
            let open = call.start + self.code[call.start..].find('(')?;
            let name = self.code[..open]
                .bytes()
                .rposition(|byte| !(ident_byte(byte) || byte == b':'))
                .map_or(0, |at| at + 1);
            let bounded = name == self.region.start
                || self.code[..name].ends_with([' ', '(', '!', '~'])
                || self.code[..name].ends_with('-') && !self.code[..name].ends_with("--");
            // `__handed_rbx(0x1234, v1)` notes what a handler gets: with such
            // names the text says what it has no C for.
            let callee = &self.code[name..open];
            let noted = callee.starts_with("__") && !callee.starts_with("__cxa_");
            let fixed = callee.starts_with("_mm_")
                || self.functions.contains(callee) && !self.external(callee);
            if name == open
                || noted
                || !(fixed || self.own(callee))
                || self.code.as_bytes()[name].is_ascii_digit()
                || !bounded
                || !(open < self.place && self.end < call.end)
            {
                return None;
            }
            self.lists.push(open);
        }
        Some(())
    }

    /// What is computed after the value, if at all: behind the first `&&`,
    /// `||` or `?` whose left operand has the value, to the end of the
    /// operand that is in.
    fn later(&self) -> std::ops::Range<usize> {
        let bytes = self.code.as_bytes();
        let mut from = None;
        // The brackets open, and the fewest since the value. Behind a comma
        // at that depth stands another operand than the one with the value.
        let (mut depth, mut least, mut another) = (0i32, 0i32, false);
        for at in self.end..self.region.end {
            match bytes[at] {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth -= 1,
                _ => {}
            }
            if let Some(from) = from {
                if depth < least || depth == least && bytes[at] == b',' {
                    return from..at;
                }
                continue;
            }
            if depth < least {
                (least, another) = (depth, false);
            }
            another |= depth == least && bytes[at] == b',';
            let stops = ["&& ", "|| ", "? "]
                .iter()
                .any(|sign| self.code[at..].starts_with(sign));
            if stops && depth == least && !another {
                from = Some(at);
            }
        }
        from.unwrap_or(self.region.end)..self.region.end
    }

    /// Whether the region computes the value in any case, and what it may
    /// compute before is the same after the call.
    fn reads_first(&self) -> bool {
        let before = &self.code[self.region.start..self.place];
        if ["&&", "||", "?"].iter().any(|sign| before.contains(sign)) {
            return false;
        }
        // What is read through the value is read after it.
        let mut end = self.end;
        while let Some(member) = self.code[end..self.region.end]
            .strip_prefix("->")
            .or_else(|| self.code[end..self.region.end].strip_prefix('.'))
        {
            let length = member.bytes().take_while(|&byte| ident_byte(byte)).count();
            end = self.region.end - member.len() + length;
        }
        let mut start = self.place;
        if before.ends_with('*') && self.operand_starts(self.place - 1) {
            start -= 1;
        }
        let later = self.later();
        let mut aside = vec![start..end, later];
        aside.extend(self.lists.iter().map(|&open| {
            let name = self.code[..open]
                .bytes()
                .rposition(|byte| !(ident_byte(byte) || byte == b':'))
                .map_or(0, |at| at + 1);
            name..open
        }));
        self.still(self.region.clone(), &aside)
    }

    /// Whether what a `*` before `at` reads is where the value says:
    /// `*(T *)(v1 + 8)`.
    fn leads_to_value(&self, at: usize) -> bool {
        let code = &self.code[..self.region.end];
        let close = |open: usize| closing(code, open, &code_ranges(code));
        if !code[at..].starts_with('(') {
            return false;
        }
        let Some(cast) = close(at).filter(|&close| type_name(&code[at + 1..close])) else {
            return false;
        };
        cast + 1 == self.place
            || code[cast + 1..].starts_with('(')
                && close(cast + 1).is_some_and(|end| cast < self.place && self.place < end)
    }

    /// Whether an operand starts at `at`, so that a `*` there reads memory.
    fn operand_starts(&self, at: usize) -> bool {
        let before = self.code[self.region.start..at].trim_end();
        before.is_empty()
            || before.ends_with(['(', ',', '!', '~', '=', '<', '>', '+', '-', '|', '^', '&'])
    }

    /// Whether `name` is a variable or a parameter of the function that
    /// nothing reaches but by its name: the text takes no address of it, and
    /// none by a register of the stack.
    fn own(&self, name: &str) -> bool {
        let address = format!("&{name}");
        let generated = name.starts_with('v') && super::literals::generated_name(name);
        (generated && self.local(name) || self.parameter(name))
            && !self.external(name)
            && !(self.lines.iter()).any(|line| ["rsp", "rbp"].iter().any(|it| named(line, it) > 0))
            && !self.lines.iter().any(|line| {
                line.match_indices(&address).any(|(at, _)| {
                    !line[at + address.len()..]
                        .bytes()
                        .next()
                        .is_some_and(ident_byte)
                        && !line[at + address.len()..].starts_with("->")
                })
            })
    }

    /// Whether the text says that `name` is an object of the program.
    fn external(&self, name: &str) -> bool {
        (self.lines.iter()).any(|line| line.contains("extern ") && named(line, name) > 0)
    }

    /// Whether the function declares the variable `name`: the program may have
    /// an object called `v8`, too.
    fn local(&self, name: &str) -> bool {
        (self.lines[self.header + 1..].iter()).any(|line| {
            let statement = line.trim_start();
            let statement = statement.strip_prefix("for (").unwrap_or(statement);
            let statement = statement.split(';').next().unwrap_or_default();
            named(statement, name) > 0 && declaration_of(statement, name).is_some()
        })
    }

    /// Whether the header declares the parameter `name`, by value.
    fn parameter(&self, name: &str) -> bool {
        let head = self.lines[self.header].as_str();
        let list = head.split_once('(').map_or("", |(_, list)| list);
        named(list, name) == 1
            && !list.contains(&format!("&{name}"))
            && !list.contains(&format!("{name}["))
    }

    /// Whether where `target` is depends on no memory.
    fn settled(&self, target: &str) -> bool {
        if has_assignment(target) {
            return false;
        }
        let plain = |path: &str| {
            !path.is_empty()
                && !path.as_bytes()[0].is_ascii_digit()
                && (path.bytes()).all(|byte| ident_byte(byte) || matches!(byte, b'.' | b':'))
        };
        if plain(target) {
            return true;
        }
        if let Some((base, path)) = target.split_once("->") {
            return self.own(base) && plain(path);
        }
        if let Some(rest) = target.strip_prefix('*') {
            return self.still_text(rest);
        }
        if let Some((base, index)) = target.split_once('[') {
            return self.own(base)
                && index
                    .strip_suffix(']')
                    .is_some_and(|index| !index.contains(']') && self.still_text(index));
        }
        // `struct X *v2`, `uint32_t count`
        let name = target
            .rfind([' ', '*'])
            .map_or(target, |at| &target[at + 1..]);
        plain(name) && !name.contains(['.', ':']) && declaration_of(target, name).is_some()
    }

    /// Whether `text` computes the same wherever it runs.
    fn still_text(&self, text: &str) -> bool {
        let reader = Reader {
            lines: self.lines,
            functions: self.functions,
            header: self.header,
            line: "",
            code: text.to_owned(),
            place: 0,
            end: 0,
            region: 0..text.len(),
            condition: false,
            target: None,
            lists: Vec::new(),
        };
        reader.still(0..text.len(), &[])
    }

    /// Whether the code of `range` without the parts `aside` is made of
    /// numbers, literals, addresses and the function's own variables.
    fn still(&self, range: std::ops::Range<usize>, aside: &[std::ops::Range<usize>]) -> bool {
        let code = &self.code[..range.end];
        let bytes = code.as_bytes();
        let run = |at: usize| {
            bytes[at..]
                .iter()
                .take_while(|&&byte| ident_byte(byte))
                .count()
        };
        let mut at = range.start;
        // Whether an operand ends here, so that `*` and `&` take two.
        let mut operand = false;
        while at < code.len() {
            if let Some(part) = aside.iter().find(|part| part.start == at && part.end > at) {
                operand = true;
                at = part.end;
                continue;
            }
            match bytes[at] {
                b' ' | b'+' | b'-' | b'|' | b'^' | b'~' | b'!' | b'<' | b'>' | b'=' | b','
                | b'?' | b':' => {
                    operand &= bytes[at] == b' ';
                    if code[at..].starts_with("->") || code[at..].starts_with("::") {
                        return false;
                    }
                }
                b'/' | b'%' => {
                    // No division that may fail.
                    let divisor = code[at + 1..].trim_start();
                    if !divisor.starts_with(|c: char| ('1'..='9').contains(&c)) {
                        return false;
                    }
                    operand = false;
                }
                b'"' => operand = true,
                b'(' => {
                    let close = closing(code, at, &code_ranges(code));
                    if let Some(close) = close.filter(|&close| type_name(&code[at + 1..close])) {
                        at = close + 1;
                        operand = false;
                        continue;
                    }
                    operand = false;
                }
                b')' => operand = true,
                b'*' if operand => operand = false,
                // What is read where the value says is read after it.
                b'*' if self.leads_to_value(at + 1) => {}
                b'&' if operand => {
                    at += usize::from(code[at..].starts_with("&&"));
                    operand = false;
                }
                b'&' => {
                    // The address of an object, or of a member of what a
                    // variable points to.
                    let length = run(at + 1);
                    let mut end = at + 1 + length;
                    if aside.iter().any(|part| part.start == at + 1)
                        || length == 0
                        || bytes[at + 1].is_ascii_digit()
                    {
                        return false;
                    }
                    if code[end..].starts_with("->") {
                        if !self.own(&code[at + 1..end]) {
                            return false;
                        }
                        end += 2 + run(end + 2);
                    }
                    while code[end..].starts_with(['.', ':']) {
                        end += 1 + run(end + 1);
                    }
                    if code[end..].starts_with(['(', '[', '<']) || code[end..].starts_with("->") {
                        return false;
                    }
                    operand = true;
                    at = end;
                    continue;
                }
                byte if byte.is_ascii_digit() => {
                    while bytes.get(at).is_some_and(|&b| ident_byte(b) || b == b'.') {
                        at += 1;
                    }
                    operand = true;
                    continue;
                }
                byte if ident_byte(byte) => {
                    let end = at + run(at);
                    let name = &code[at..end];
                    let helper = code[end..].starts_with('(') && HARMLESS.contains(&name);
                    let alone = !code[end..].starts_with(['(', '[', '.'])
                        && !code[end..].starts_with("->")
                        && !code[end..].starts_with("::");
                    let value = matches!(name, "true" | "false" | "nullptr") || self.own(name);
                    if !(helper || alone && value) {
                        return false;
                    }
                    at = end;
                    operand = !helper;
                    continue;
                }
                _ => return false,
            }
            at += 1;
        }
        true
    }

    /// The code before and behind the variable in its region.
    fn around(&self) -> (&str, &str) {
        (
            &self.code[self.region.start..self.place],
            &self.code[self.end..self.region.end],
        )
    }

    /// The number the variable is compared with for equality, and whether it
    /// is written in hexadecimal. `v1`, `!v1` and `v1 && c` as conditions
    /// compare it with 0.
    fn compared(&self) -> Option<(u64, bool)> {
        let (before, after) = self.around();
        let joined = |rest: &str| {
            rest.is_empty()
                || [")", " &&", " ||", " ?"]
                    .iter()
                    .any(|it| rest.starts_with(it))
        };
        if before.ends_with('!') {
            return Some((0, false));
        }
        let opens = before.trim_end().is_empty() || before.ends_with('(');
        let truth = [" && ", " || ", " ? "]
            .iter()
            .any(|it| after.starts_with(it));
        if opens && truth || self.condition && before.is_empty() && after.is_empty() {
            return Some((0, false));
        }
        let rest = after
            .strip_prefix(" == ")
            .or_else(|| after.strip_prefix(" != "))?;
        let length = rest.bytes().take_while(|&byte| ident_byte(byte)).count();
        let (number, rest) = rest.split_at(length);
        let value = match number.strip_prefix("0x") {
            Some(digits) => (u64::from_str_radix(digits, 16).ok()?, true),
            None => (number.parse().ok()?, false),
        };
        (opens && joined(rest)).then_some(value)
    }

    /// The type the whole value is converted to, where the text shows it.
    fn converted_to(&self) -> Option<Shown> {
        let (before, after) = self.around();
        if let Some(open) = before
            .ends_with(')')
            .then(|| opening(self.code.as_bytes(), self.place - 1))
            .flatten()
            .filter(|&open| open >= self.region.start)
        {
            return Some(&self.code[open + 1..self.place - 1])
                .filter(|ty| type_name(ty))
                .filter(|_| !after.starts_with(['-', '[', '.', '(']))
                .and_then(spelled);
        }
        if !before.trim().is_empty() || !after.trim().is_empty() {
            return None;
        }
        let target = self.target?;
        if target == "return" {
            let head = &self.lines[self.header];
            let name = head[..head.find('(')?].rfind([' ', '*'])? + 1;
            let ty = head[..name].trim_end();
            return (type_name(ty) && !head.contains("/*~*/")).then(|| spelled(ty))?;
        }
        let name = &target[target.rfind([' ', '*']).map_or(0, |at| at + 1)..];
        if let Some(ty) = declaration_of(target, name) {
            return spelled(&ty);
        }
        let types = Types {
            lines: self.lines,
            header: self.header,
        };
        match types.of(target) {
            Shown::Unknown => None,
            shown => Some(shown),
        }
    }

    /// Whether the statement reads through the value or calls it.
    fn through(&self) -> bool {
        let (_, after) = self.around();
        after.starts_with(['.', '[', '(']) || after.starts_with("->")
    }

    /// Whether the variable is a whole argument of a call. One the text
    /// notes as a floating-point number is none.
    fn argument(&self) -> bool {
        let (before, after) = self.around();
        let noted = self.line[..self.place].trim_end().ends_with("*/");
        !noted
            && !self.lists.is_empty()
            && before.trim_end().ends_with(['(', ','])
            && after.starts_with([')', ','])
    }
}

/// Whether the call needs the cast of a variable of the type `target`, where
/// it gives a `gives`, for `reader` to get the number it gets now. None where
/// no cast says it.
///
/// A callee the text knows no type of gives its register, 64 bits. What is
/// compared with a small constant for equality is the same number in any
/// wider type, and what an integer type takes does not depend on the bits
/// above it.
fn conversion(target: &Shown, gives: Option<&Shown>, reader: &Reader) -> Option<bool> {
    use Shown::{Double, Float, Integer, Other};
    let pointer = |shown: &Shown| matches!(shown, Other(ty) if ty.ends_with('*'));
    let plain = match target {
        Integer { .. } | Float | Double => true,
        Other(ty) => ty.ends_with('*') || ty.starts_with("enum "),
        _ => false,
    };
    if !plain {
        return None;
    }
    if gives == Some(target) {
        return Some(false);
    }
    let compared = reader.compared();
    let to = reader.converted_to();
    if reader.through() {
        return None;
    }
    let Integer { bits, .. } = *target else {
        let null = pointer(target)
            && compared == Some((0, false))
            && gives
                .is_none_or(|gives| pointer(gives) || matches!(gives, Integer { bits: 64, .. }));
        let same =
            to.as_ref() == Some(target) && gives.is_none_or(|gives| !matches!(gives, Other(_)));
        return (null || same).then_some(false);
    };
    let from = match gives {
        None => 64,
        Some(Integer { bits, .. }) => *bits,
        Some(Other(ty)) if ty.ends_with('*') && bits == 64 => 64,
        Some(Other(ty)) if ty.starts_with("enum ") => return Some(true),
        Some(_) => return None,
    };
    if let Some((number, hexadecimal)) = compared
        && (number == 0 || !gives.is_some_and(pointer))
    {
        // A number neither type has with its highest bit set. What the text
        // knows no type of may be an `int`.
        let width = if gives.is_some() { from.max(32) } else { 32 };
        let small = bits > 1 && number <= u64::MAX >> (65 - bits.min(width));
        // C reads such a hexadecimal number as an unsigned one.
        let whole = from == bits
            && bits >= 32
            && hexadecimal
            && number > i64::MAX as u64 >> (64 - bits)
            && number <= u64::MAX >> (64 - bits);
        if small && from <= bits || whole || number == 0 && bits == 1 && gives.is_some() {
            return Some(false);
        }
    }
    if let Some(Integer { bits: taken, .. }) = to
        && taken > 1
        && taken <= bits
        && !gives.is_some_and(pointer)
    {
        return Some(false);
    }
    Some(!(bits == 64 && gives.is_none() && reader.argument()))
}
