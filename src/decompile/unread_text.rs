//! What the readable view (`super::guesses`) leaves out of a body because
//! nothing reads it: values computed for no reader, the bits above a byte
//! where only the byte is read ([`drop_unread_values`]), and the results of
//! a function declared `void /*~*/` ([`drop_results`]).
//!
//! The default text shows RAX at each return, `return /*?*/ v3;`, and
//! hands a leftover through the joins before it (`v3 = f(v2);`,
//! `v3 = v5;`). With no result, a variable only returns name is no part of
//! the function: its declaration and assignments go, a call stays as a
//! statement, and an arm left empty goes with them. A value that stays
//! named elsewhere is kept at the return in a comment, `return /*~ v1 */;`,
//! unless the values that reach the return reach no reader: those go, and the
//! comment with them ([`drop_unreached`]).
//! Nothing is changed where a line is not one of the forms read here.
//! What of the unread values reads memory and may go all the same is told by
//! [`super::unread_tables`].

use std::collections::HashMap;
use std::ops::Range;

use super::guesses::{
    Returned, UNCLAIMED, byte_merge, closing, code_ranges, commentable, ident_byte,
    identifier_places, in_code, returns, without_notes,
};
use super::text_flow::{Flow, Step};
use super::unread_tables::{address_only, unpointed, unread_tables};

/// Values followed to their readers in one body.
const MAX_FOLLOWED: usize = 256;

/// Ends the name of an object of the program called as a value is, `v8`,
/// while this module reads the text: a store to it is no value's.
const OF_PROGRAM: &str = "__of_program";

/// The objects whose names are those of values, or of anything else the
/// printer names itself (`local_20`, `frame`): what the `extern` lines of
/// `lines` declare, and the parameters that are references, which name an
/// object of the caller's.
fn program_values(lines: &[String]) -> Vec<String> {
    let header = super::guesses::declaration(lines)
        .map(|at| without_notes(&lines[at]))
        .unwrap_or_default();
    let list = header.split_once('(').map_or("", |(_, list)| list);
    lines
        .iter()
        .filter_map(|line| line.trim_start().strip_prefix("extern "))
        .chain(list.split(',').filter(|parameter| parameter.contains('&')))
        .flat_map(|line| words(line).map(|(_, word)| word))
        .filter(|word| numbered(word))
        .map(str::to_owned)
        .chain(
            (lines.iter())
                .filter_map(|line| declared_object(line))
                .filter(|name| of_the_printer(name))
                .map(str::to_owned),
        )
        .collect()
}

/// The object an `extern` line declares: `table` of
/// `extern struct s_1 (*table)[4];`.
fn declared_object(line: &str) -> Option<&str> {
    let line = line.trim_start().strip_prefix("extern ")?;
    let line = line.split([';', '=']).next()?;
    let line = match line.split_once("(*") {
        Some((_, inner)) => inner.split(')').next()?,
        None => line,
    };
    words(line.split('[').next()?).last().map(|(_, word)| word)
}

/// Whether the printer gives a name spelled like `word` to a value, a
/// register, its own frame or an intrinsic of its own.
fn of_the_printer(word: &str) -> bool {
    numbered(word)
        || register(word)
        || word == "frame"
        || word.starts_with("unknown_")
        || super::literals::slot_name(word)
        || word.starts_with("_mm_")
        || word.ends_with("_t")
        || super::fold_loads::BIT_HELPERS.contains(&word)
}

/// Marks the `objects` in `lines`, where there are any.
fn mark(lines: &mut [String], objects: &[String]) {
    if objects.is_empty() {
        return;
    }
    for line in lines {
        let places: Vec<usize> = words(line)
            .filter(|(_, word)| objects.iter().any(|object| object == word))
            .map(|(at, word)| at + word.len())
            .collect();
        for at in places.into_iter().rev() {
            line.insert_str(at, OF_PROGRAM);
        }
    }
}

/// The vector types of `<immintrin.h>`.
const VECTORS: [&str; 3] = ["__m128", "__m128d", "__m128i"];

/// Stand for the brackets of a vector's lane, `v1[2]`, while this module
/// reads the text: an index reads memory, a lane does not.
const LANE: [char; 2] = ['\u{1}', '\u{2}'];

/// Marks the lanes read in `lines` of the vectors the text declares, `v1[2]`,
/// and of a register taken as one, `((__m128)xmm0)[1]`: see [`LANE`]. True
/// where there are any.
fn mark_lanes(lines: &mut [String]) -> bool {
    let mut vectors = std::collections::HashSet::new();
    for line in lines.iter().filter(|line| line.contains("__m128")) {
        if line.trim_start().starts_with("extern ") {
            continue;
        }
        for (at, word) in words(line).filter(|(_, word)| VECTORS.contains(word)) {
            if let Some(names) = line[at + word.len()..].strip_prefix(' ') {
                let end = names.find([';', '=', ')']).unwrap_or(names.len());
                let names = names[..end].split(',').map(str::trim);
                // `__m128 xmm0, float xmm1` ends at the next type.
                vectors.extend(
                    names
                        .take_while(|name| identifier(name))
                        .filter(|name| !name.ends_with(OF_PROGRAM))
                        .map(str::to_owned),
                );
            }
        }
    }
    let mut any = false;
    for line in lines {
        let lanes: Vec<usize> = line
            .match_indices('[')
            .map(|(open, _)| open)
            .filter(|&open| {
                matches!(
                    line.as_bytes().get(open + 1..open + 3),
                    Some([b'0'..=b'3', b']'])
                ) && lane_of(&line[..open], &vectors)
            })
            .collect();
        any |= !lanes.is_empty();
        for open in lanes {
            line.replace_range(open..=open, "\u{1}");
            line.replace_range(open + 2..=open + 2, "\u{2}");
        }
    }
    any
}

/// Whether `before`, the text up to an index, ends in one of `vectors` or in
/// a register taken as a vector.
fn lane_of(before: &str, vectors: &std::collections::HashSet<String>) -> bool {
    let place = before.strip_suffix(')').unwrap_or(before);
    let start = place
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map_or(0, |at| at + 1);
    let (front, name) = place.split_at(start);
    if place.len() < before.len() {
        register(name)
            && VECTORS
                .iter()
                .any(|ty| front.ends_with(&format!("(({ty})")))
    } else {
        vectors.contains(name) && !front.ends_with(['.', '>'])
    }
}

/// `lines` as this module's readers take them: see [`mark`] and
/// [`mark_lanes`].
fn marked(lines: &[String]) -> std::borrow::Cow<'_, [String]> {
    let objects = program_values(lines);
    if objects.is_empty() && !lines.iter().any(|line| line.contains("__m128")) {
        return lines.into();
    }
    let mut lines = lines.to_vec();
    mark(&mut lines, &objects);
    mark_lanes(&mut lines);
    lines.into()
}

/// What `change` makes of `lines` where it reads them as [`marked`].
pub(super) fn with_marks<T>(
    lines: &mut Vec<String>,
    change: impl FnOnce(&mut Vec<String>) -> T,
) -> T {
    let objects = program_values(lines);
    mark(lines, &objects);
    let lanes = mark_lanes(lines);
    let out = change(lines);
    if lanes {
        for line in lines.iter_mut().filter(|line| line.contains(LANE)) {
            *line = line.replace(LANE[0], "[").replace(LANE[1], "]");
        }
    }
    if !objects.is_empty() {
        for line in lines.iter_mut().filter(|line| line.contains(OF_PROGRAM)) {
            *line = line.replace(OF_PROGRAM, "");
        }
    }
    out
}

/// Whether `name` is an object of the program and no value: see
/// [`program_values`].
pub(super) fn of_program(lines: &[String], name: &str) -> bool {
    program_values(lines).iter().any(|object| object == name)
}

/// Make the function whose declaration is `lines[at]` return nothing:
/// false, with nothing changed, where a return's value cannot go.
pub(super) fn drop_results(lines: &mut Vec<String>, at: usize) -> bool {
    with_marks(lines, |lines| drop_marked_results(lines, at))
}

fn drop_marked_results(lines: &mut Vec<String>, at: usize) -> bool {
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return false;
    };
    let mut body = lines[at + 1..at + 1 + end].to_vec();
    let Some(returned) = plain_returns(&mut body, &own_values(lines)) else {
        return false;
    };
    let own = parameters(&lines[at]);
    drop_unread(&mut body, returned.clone(), &own);
    drop_unreached(&mut body, returned, &own);
    if body.last().is_some_and(|line| line.trim() == "return;")
        && !body
            .iter()
            .rev()
            .nth(1)
            .is_some_and(|line| line.trim_end().ends_with(':'))
    {
        body.pop();
    }
    lines.splice(at + 1..at + 1 + end, body);
    true
}

/// Take the values out of the returns of `body`: a variable's name is
/// handed back (and stays in a comment until [`drop_unread`] knows whether
/// it goes), a call or a read of memory becomes a statement before the return,
/// anything else moves into a comment. `None` for a return this does not
/// read. `own` are the function's [`own_values`].
fn plain_returns(body: &mut Vec<String>, own: &[String]) -> Option<Vec<String>> {
    let mut variables: Vec<String> = Vec::new();
    let mut at = 0;
    while at < body.len() {
        let line = body[at].clone();
        let found = returns(&line);
        let mut text = line.clone();
        let mut statement = None;
        let several = found.len() > 1;
        for (returned, range) in found.into_iter().rev() {
            if matches!(returned, Returned::Nothing) {
                continue;
            }
            let expression = line[range.clone()].trim();
            let expression = expression
                .strip_prefix(UNCLAIMED)
                .unwrap_or(expression)
                .trim();
            let value = uncast(expression);
            if let Some(read) = read_alone(expression, own) {
                if several {
                    return None;
                }
                statement = Some((range, read));
            } else if identifier(value) {
                if !variables.iter().any(|known| known == value) {
                    variables.push(value.to_owned());
                }
                text.replace_range(range, &format!(" /*~ {value} */"));
            } else if commentable(&without_notes(expression)) {
                let value = without_notes(expression);
                text.replace_range(range, &format!(" /*~ {value} */"));
            } else if single_call(&plain_callee(unwrapped(value))) && !several {
                statement = Some((range, unwrapped(value).to_owned()));
            } else {
                return None;
            }
        }
        if let Some((range, value)) = statement {
            let lines = stated(&line, range, &value)?;
            let count = lines.len();
            body.splice(at..=at, lines);
            at += count;
            continue;
        }
        body[at] = text;
        at += 1;
    }
    Some(variables)
}

/// The statement that does what the value `expression` of a return does where
/// the function has no result, `(void)rdi[1]`: `None` where that is nothing,
/// or a call, or where the read needs a name the text does not declare. A
/// compiler keeps a read nothing uses only for its effect (a volatile one),
/// and a comment reads nothing.
pub(super) fn read_alone(expression: &str, own: &[String]) -> Option<String> {
    let statements: Vec<String> = separate_reads(expression, own)?
        .iter()
        .map(|value| match top_level(value, b' ') {
            true => format!("(void)({value})"),
            false => format!("(void){}", uncast(value)),
        })
        .collect();
    (!statements.is_empty()).then(|| statements.join("; "))
}

/// What `expression`, which calls nothing, reads, without the names the text
/// does not declare: `rdi[1]` of `(rax & 0xffffffffffffff00) | rdi[1]`, and
/// the whole of it where it names none. Empty where it reads nothing, `None`
/// where a read cannot do without such a name.
pub(super) fn separate_reads(expression: &str, own: &[String]) -> Option<Vec<String>> {
    let value = without_notes(expression);
    let value = value.trim();
    if !commentable(value) || !reads(value, own) {
        return Some(Vec::new());
    }
    if !undeclared(value, own) {
        return Some(vec![value.to_owned()]);
    }
    let bare = unwrapped(bare_value(value).trim_start_matches(['~', '-', '!']));
    if bare.len() < value.len() {
        return separate_reads(bare, own);
    }
    let parts = operands(bare).filter(|parts| parts.len() > 1)?;
    let mut found = Vec::new();
    for part in &parts {
        found.extend(separate_reads(unwrapped(part), own)?);
    }
    (!found.is_empty()).then_some(found)
}

/// The operands of `value`, all of which it evaluates: of `a | (b + c)` `a`
/// and `(b + c)`. `None` for a choice, and for a division, which may fault.
fn operands(value: &str) -> Option<Vec<&str>> {
    let ranges = code_ranges(value);
    let mut depth = 0usize;
    let mut spaces = Vec::new();
    for (at, byte) in value.bytes().enumerate() {
        match byte {
            _ if !in_code(&ranges, at) => {}
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            b' ' if depth == 0 => spaces.push(at),
            _ => {}
        }
    }
    let mut parts = Vec::new();
    let mut from = 0;
    for pair in spaces.chunks(2) {
        let &[before, after] = pair else {
            return None;
        };
        if !matches!(
            &value[before + 1..after],
            "|" | "&" | "^" | "+" | "-" | "*" | "<<" | ">>" | "==" | "!=" | "<" | ">" | "<=" | ">="
        ) {
            return None;
        }
        parts.push(&value[from..before]);
        from = after + 1;
    }
    parts.push(&value[from..]);
    Some(parts)
}

/// Whether `value` names a register the text does not declare: what one holds
/// where the function starts and no parameter says, or after a call.
pub(super) fn undeclared(value: &str, own: &[String]) -> bool {
    words(value).any(|(at, word)| {
        (register(word) || word.starts_with("unknown_"))
            && !value[..at].ends_with(['.', '>'])
            && !own.iter().any(|name| name == word)
    })
}

/// Whether `value` reads memory or may fault, whatever pointer types it is
/// cast to: the address of a member (`&v1->next`, `&home.home_18`) does not.
pub(super) fn reads(value: &str, own: &[String]) -> bool {
    let value = without_notes(value);
    let value = bare_value(&value);
    let place = value
        .strip_prefix('&')
        .is_some_and(|place| place.split('.').all(identifier));
    !place && !address_only(value, own) && loads(value, own)
}

/// The lines for `line`, whose return of `range` gives a value of a function
/// without a result: `value` as a statement, then the return. `None` where the
/// line is more than that return and the condition of an `if`.
pub(super) fn stated(line: &str, range: Range<usize>, value: &str) -> Option<Vec<String>> {
    let start = range.start.checked_sub("return".len())?;
    let (before, after) = (line[..start].trim(), line[range.end + 1..].trim());
    // A note on the call (`/* arguments inferred */`) stays with it.
    let after = if after.is_empty() {
        String::new()
    } else if after.starts_with("/*") && after.ends_with("*/") {
        format!(" {after}")
    } else {
        return None;
    };
    let indent = &line[..line.len() - line.trim_start().len()];
    if before.is_empty() {
        Some(vec![
            format!("{indent}{value};{after}"),
            format!("{indent}return;"),
        ])
    } else if guard(before) {
        Some(vec![
            format!("{indent}{before} {{"),
            format!("{indent}    {value};{after}"),
            format!("{indent}    return;"),
            format!("{indent}}}"),
        ])
    } else {
        None
    }
}

/// Starts the note of the arguments a callee does not use
/// (`guesses::leftover_arguments`): ` /*~ not read by the callee: r8 v5 */`.
pub(super) const NOT_READ: &str = "/*~ not read by the callee: ";

/// Name only the register, `r8`, in the notes of arguments a callee does not
/// use where the variable `v5` it holds is given values for no other reader,
/// `v5 = r8;` or `v5 = v2 >> 31;`, and take those values out: what the
/// register happens to hold there is no part of the program.
fn forget_noted(body: &mut Vec<String>, own: &[String]) -> bool {
    let mut names: Vec<String> = Vec::new();
    for line in body.iter() {
        for (at, _) in line.match_indices(NOT_READ) {
            let note = &line[at + NOT_READ.len()..];
            let note = &note[..note.find(" */").unwrap_or(0)];
            for name in note.split(", ").filter_map(noted_variable) {
                if !names.iter().any(|known| known == name) {
                    names.push(name.to_owned());
                }
            }
        }
    }
    let mut changed = false;
    for name in names.into_iter().take(MAX_FOLLOWED) {
        let mut left: Vec<String> = body
            .iter()
            .map(|line| {
                if line.contains(NOT_READ) {
                    without_argument(line, &name)
                } else {
                    line.clone()
                }
            })
            .collect();
        let before = left.len();
        drop_unreached(&mut left, vec![name], own);
        if left.len() != before {
            *body = left;
            changed = true;
        }
    }
    changed
}

/// `line` with only the values, not the registers, in its [`NOT_READ`] notes.
fn noted_values(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(NOT_READ) {
        let (before, note) = rest.split_at(at + NOT_READ.len());
        out.push_str(before);
        let end = note.find(" */").unwrap_or(note.len());
        let values: Vec<&str> = note[..end]
            .split(", ")
            .map(|item| item.split_once(' ').map_or("", |(_, value)| value))
            .collect();
        out.push_str(&values.join(", "));
        rest = &note[end..];
    }
    out + rest
}

/// The variable an item `r8 v5` of a [`NOT_READ`] note names.
fn noted_variable(item: &str) -> Option<&str> {
    item.split_once(' ')
        .map(|(_, value)| uncast(value))
        .filter(|value| numbered(value))
}

/// `line` with its [`NOT_READ`] notes naming only the register of the items
/// that hold the variable `name`.
fn without_argument(line: &str, name: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(NOT_READ) {
        let (before, note) = rest.split_at(at + NOT_READ.len());
        out.push_str(before);
        let end = note.find(" */").unwrap_or(note.len());
        let items: Vec<&str> = note[..end]
            .split(", ")
            .map(|item| match noted_variable(item) {
                Some(variable) if variable == name => item.split(' ').next().unwrap_or(item),
                _ => item,
            })
            .collect();
        out.push_str(&items.join(", "));
        rest = &note[end..];
    }
    out + rest
}

/// The lines that name a variable, and what each does with it, `None` where
/// its address is taken.
type Named = (Vec<usize>, Option<HashMap<usize, Line>>);

/// The lines `v1 = r8;`, `v1 = v2;` and `v1 = 0;` of `body` whose value no
/// line reads before another takes its place: what a register held on a way
/// where only an argument the text no longer shows took it, or a constant
/// that decided a test left out (`assigned_tests`). So does the entry of a
/// jump table read just before its `switch` ([`jump_target`]), and a byte put
/// into a register, `v1 = (v2 & 0xffffffffffffff00) | v3;` (`mov al, cl`),
/// whose only reader was a `return` that shows AL alone. `own` are the names
/// of the function's parameters.
fn unread_copies(body: &[String], own: &[String]) -> Vec<usize> {
    let copied = |at: usize, line: &str| -> Option<String> {
        let (name, value) = line.trim().strip_suffix(';')?.split_once(" = ")?;
        if numbered(name) && jump_target(body, at, value, own) {
            return Some(name.to_owned());
        }
        // `v1 = (uint32_t)v2;` of an `int32_t v2` is one.
        let value = (value.strip_prefix("(uint32_t)"))
            .filter(|value| numbered(value))
            .unwrap_or(value);
        // `v1 = (__m128)xmm0;` too.
        let value = VECTORS
            .iter()
            .find_map(|ty| value.strip_prefix(&format!("({ty})")))
            .unwrap_or(value);
        // And `v1 = (uint32_t *)v2;`.
        let plain = unpointed(value);
        let copy = identifier(plain)
            && (numbered(plain) || register(plain) || own.iter().any(|own| own == plain));
        let merged = || {
            byte_merge(value)
                .is_some_and(|(upper, low)| pure(upper) && pure(low) && !loads(value, own))
        };
        (numbered(name) && (copy || number(value) || merged() || address_only(value, own)))
            .then(|| name.to_owned())
    };
    let copies: Vec<(usize, String)> = body
        .iter()
        .enumerate()
        .filter_map(|(at, line)| Some((at, copied(at, line)?)))
        .collect();
    if copies.is_empty() {
        return Vec::new();
    }
    let Some(flow) = Flow::of(body) else {
        return Vec::new();
    };
    let mut named: HashMap<&str, Named> = copies
        .iter()
        .map(|(_, name)| (name.as_str(), Default::default()))
        .collect();
    for (at, line) in body.iter().enumerate() {
        for (_, word) in words(line) {
            if let Some((lines, _)) = named.get_mut(word)
                && lines.last() != Some(&at)
            {
                lines.push(at);
            }
        }
    }
    for (name, (lines, uses)) in &mut named {
        let taken = lines.iter().any(|&at| takes_address(&body[at], name));
        *uses = (!taken).then(|| uses_on(body, name, lines));
    }
    copies
        .iter()
        .filter(|(at, name)| {
            named[name.as_str()]
                .1
                .as_ref()
                .is_some_and(|uses| unread_value(&flow, uses, *at))
        })
        .map(|&(at, _)| at)
        .collect()
}

/// Whether `text` is an integer constant: `0`, `0xffffffff`.
fn number(text: &str) -> bool {
    let digits = text.strip_prefix("0x").unwrap_or(text);
    let hex = digits.len() < text.len();
    !digits.is_empty()
        && digits.bytes().all(|byte| match hex {
            true => byte.is_ascii_hexdigit(),
            false => byte.is_ascii_digit(),
        })
}

/// Whether the text takes the address of `name`: it may be read without its
/// name then.
pub(super) fn address_taken(body: &[String], name: &str) -> bool {
    body.iter().any(|line| takes_address(line, name))
}

fn takes_address(line: &str, name: &str) -> bool {
    places(line, name).into_iter().any(|at| {
        let before = &line[..at];
        before.ends_with('&') && !before.ends_with("&&")
    })
}

/// A line that names a variable: whether it reads it, and the value it
/// gives it after that ([`Use::Assigned`]).
pub(super) struct Line {
    reads: bool,
    gives: Option<Given>,
}

struct Given {
    condition: String,
    value: String,
    declares: bool,
}

/// Whether every line that reads the value line `at` gives a variable,
/// before another value takes its place, is one `wanted` says yes to, and
/// whether there is one; `uses` are the lines that name the variable.
fn readers(
    flow: &Flow,
    uses: &HashMap<usize, Line>,
    at: usize,
    wanted: impl Fn(usize) -> bool,
) -> (bool, bool) {
    let (mut all, mut any) = (true, false);
    flow.walk(at, |line| {
        let Some(used) = uses.get(&line) else {
            return Step::On;
        };
        if used.reads {
            any = true;
            all = wanted(line);
            if !all {
                return Step::End;
            }
        }
        match &used.gives {
            Some(given) if given.condition.is_empty() => Step::Stop,
            _ => Step::On,
        }
    });
    (all, any)
}

/// Whether nothing reads the value line `at` gives a variable.
pub(super) fn unread_value(flow: &Flow, uses: &HashMap<usize, Line>, at: usize) -> bool {
    readers(flow, uses, at, |_| false).0
}

/// The value of the statement `v = f(v);`, which reads the variable `name`
/// and gives it another value.
fn own_step(line: &str, name: &str) -> Option<String> {
    let value = line
        .trim()
        .strip_prefix(name)?
        .strip_prefix(" = ")?
        .strip_suffix(';')?;
    (!b",;=".iter().any(|&byte| top_level(value, byte)) && !value.contains(&format!("{name} = ")))
        .then(|| value.to_owned())
}

/// The lines of `body` that name `name`, and how. The bits above a byte that
/// a note names are read: the note says what they are.
pub(super) fn uses_of(body: &[String], name: &str) -> HashMap<usize, Line> {
    let lines: Vec<usize> = (0..body.len())
        .filter(|&at| mentions(&body[at], name))
        .collect();
    uses_on(body, name, &lines)
}

/// [`uses_of`] where `lines` are all that name `name`.
fn uses_on(body: &[String], name: &str, lines: &[usize]) -> HashMap<usize, Line> {
    let returned = format!("return /*~ {name} */;");
    lines
        .iter()
        .map(|&at| {
            let line = &body[at];
            let (reads, gives) = match use_of(line, name) {
                Use::Noted => (mentions(&line.replace(&returned, ""), name), None),
                Use::Declared => (false, None),
                Use::Read => (
                    true,
                    own_step(line, name).map(|value| Given {
                        condition: String::new(),
                        value,
                        declares: false,
                    }),
                ),
                Use::Assigned {
                    condition,
                    value,
                    declares,
                } => (
                    false,
                    Some(Given {
                        condition,
                        value,
                        declares,
                    }),
                ),
            };
            (at, Line { reads, gives })
        })
        .collect()
}

/// Remove the values given to the variables of `work`, which a function
/// declared `void` left in the result register, that no line reads before
/// another value takes their place: `v2 = v4;` on the ways to a return, of a
/// `v2` read elsewhere. A call stays as a statement. Where one of them comes
/// from memory all stay, and the returns go on naming the variable
/// ([`drop_unread`]).
fn drop_unreached(body: &mut Vec<String>, mut work: Vec<String>, own: &[String]) {
    let mut done: Vec<String> = Vec::new();
    while let Some(name) = work.pop() {
        if !numbered(&name) || done.contains(&name) || done.len() >= MAX_FOLLOWED {
            continue;
        }
        done.push(name.clone());
        let uses = uses_of(body, &name);
        if uses.is_empty() || address_taken(body, &name) {
            continue;
        }
        let Some(flow) = Flow::of(body) else {
            return;
        };
        let mut unread: Vec<(usize, &Given)> = uses
            .iter()
            .filter_map(|(&at, used)| Some((at, used.gives.as_ref()?)))
            .filter(|&(at, _)| unread_value(&flow, &uses, at))
            .collect();
        unread.sort_unstable_by_key(|&(at, _)| at);
        let goes = unread.iter().all(|(_, given)| {
            let only = uncast(&given.value);
            (computes(only) && !loads(&given.value, own) || single_call(only))
                && (given.condition.is_empty()
                    || guard(&given.condition) && idle(&given.condition["if ".len()..], own))
        });
        if unread.is_empty() || !goes {
            continue;
        }
        for &(at, given) in unread.iter().rev() {
            let Given {
                condition,
                value,
                declares,
            } = given;
            let line = body[at].clone();
            let indent = &line[..line.len() - line.trim_start().len()];
            let value = uncast(value);
            let call = !computes(value);
            work.extend(variables(value));
            if *declares {
                // The variable is given a value that is read further on.
                let Some((declared, _)) = line.split_once(" = ") else {
                    continue;
                };
                body[at] = format!("{declared};");
                if call {
                    body.insert(at + 1, format!("{indent}{value};"));
                }
            } else if call {
                let space = if condition.is_empty() { "" } else { " " };
                body[at] = format!("{indent}{condition}{space}{value};");
            } else {
                remove_statement(body, at, own);
            }
        }
        for line in body.iter_mut() {
            if mentions(line, &name) {
                *line = line.replace(&format!("return /*~ {name} */;"), "return;");
            }
        }
        drop_unread(body, vec![name], own);
    }
}

/// Whether code stands behind the body: what an exception runs, which may
/// read a variable of the body by its register alone (`rbx`).
pub(super) fn code_behind(lines: &[String]) -> bool {
    (lines.iter().map(|line| line.trim())).any(|line| !line.is_empty() && !line.starts_with("//"))
}

/// The variable a line `v2 = f(v1);`, `uint64_t v2 = f(v1);` or `if (a) v2 =
/// f(v1);` gives the result of a call.
struct Called<'l> {
    name: &'l str,
    /// Where the line names it, and where the call starts.
    place: usize,
    call: usize,
    /// It is under the condition of an `if` on the same line.
    guarded: bool,
    declares: bool,
}

/// What [`Called`] says of `line`. A note behind the statement may stand
/// there: `f(v1); /* arguments inferred */`.
fn called(line: &str) -> Option<Called<'_>> {
    let bare = without_last_note(line);
    let (place, name) = words(bare)
        .find(|&(at, word)| numbered(word) && bare[at + word.len()..].starts_with(" = "))?;
    let Use::Assigned {
        condition,
        declares,
        ..
    } = use_of(&plain_types(line), name)
    else {
        return None;
    };
    if !(condition.is_empty() || guard(&condition)) {
        return None;
    }
    let value = bare[place + name.len() + " = ".len()..].strip_suffix(';')?;
    let mut call = value.trim_start();
    // `(T)f(x)` with whatever type, and the address of a reference.
    loop {
        let bare = uncast(call);
        let cast = (bare.starts_with('('))
            .then(|| closing(bare, 0, &code_ranges(bare)))
            .flatten()
            .map(|close| &bare[close + 1..])
            .filter(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'));
        let next = cast.or(bare.strip_prefix('&')).unwrap_or(bare);
        if next.len() == call.len() {
            break;
        }
        call = next;
    }
    // `__result_xmm0()` says what a register holds, `_mm_..` computes.
    if call.starts_with('_') || !single_call(&without_template_arguments(call)) {
        return None;
    }
    Some(Called {
        name,
        place,
        call: bare.len() - ";".len() - call.len(),
        guarded: !condition.is_empty(),
        declares,
    })
}

/// `text` with the template arguments of its names left out: `f<int>(x)` is
/// `f(x)`. A comparison has a space before its sign.
fn without_template_arguments(text: &str) -> String {
    let ranges = code_ranges(text);
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    let mut at = 0;
    while at < bytes.len() {
        let opens = bytes[at] == b'<'
            && in_code(&ranges, at)
            && at > 0
            && ident_byte(bytes[at - 1])
            && !text[..at].ends_with("operator")
            && !matches!(bytes.get(at + 1), None | Some(b' ' | b'=' | b'<'));
        if !opens {
            at += 1;
            continue;
        }
        let mut depth = 0usize;
        let end = (at..bytes.len()).find(|&place| {
            match bytes[place] {
                b'<' => depth += 1,
                b'>' if bytes[place - 1] != b'-' => depth -= 1,
                _ => {}
            }
            depth == 0
        });
        let Some(end) = end else {
            break;
        };
        out.push_str(&text[from..at]);
        from = end + 1;
        at = from;
    }
    out.push_str(&text[from..]);
    out
}

/// The call `text` with a name of one word for its callee: without template
/// arguments, and `operator_delete(x)` for `operator delete[](x)`.
fn plain_callee(text: &str) -> String {
    let mut plain = without_template_arguments(text);
    for word in ["new", "delete"] {
        for name in [format!("operator {word}[]"), format!("operator {word}")] {
            plain = plain.replace(&format!("{name}("), &format!("operator_{word}("));
        }
    }
    plain
}

/// `line` as [`use_of`] reads it: without template arguments and `::`, which
/// a type may have, and without a note behind the statement that names no
/// variable.
fn plain_types(line: &str) -> String {
    let bare = without_last_note(line);
    let named = words(&line[bare.len()..]).any(|(_, word)| numbered(word));
    without_template_arguments(if named { line } else { bare }).replace("::", "__")
}

/// How `line` names the variable `name`; `None` where it gives it a value in
/// another way than a statement of its own, `(v1 = f()) != 0`.
pub(super) fn sort_of(line: &str, name: &str) -> Option<super::value_groups::Sort> {
    use super::value_groups::Sort;
    let line = plain_types(line);
    match use_of(&line, name) {
        Use::Declared => Some(Sort::Declares),
        Use::Assigned { condition, .. } => Some(Sort::Sets {
            always: condition.is_empty(),
        }),
        Use::Noted => Some(Sort::Reads),
        Use::Read if own_step(&line, name).is_some() => Some(Sort::Steps),
        Use::Read => {
            let given = places(&line, name).into_iter().any(|at| {
                let after = &line[at + name.len()..];
                let operator = after.trim_start().split(' ').next().unwrap_or_default();
                let sets =
                    operator.ends_with('=') && !matches!(operator, "==" | "!=" | "<=" | ">=");
                sets || operator.starts_with("++")
                    || operator.starts_with("--")
                    || line[..at].ends_with("++")
                    || line[..at].ends_with("--")
            });
            (!given
                && !super::tail_copies::declared(&line)
                    .iter()
                    .any(|other| other == name))
            .then_some(Sort::Reads)
        }
    }
}

/// `line` without the notes behind its statement.
fn without_last_note(line: &str) -> &str {
    let end = (code_ranges(line).into_iter().rev())
        .map(|range| range.start + line[range].trim_end().len())
        .zip(code_ranges(line).into_iter().rev())
        .find_map(|(end, range)| (end > range.start).then_some(end));
    match end {
        Some(end) if line[..end].ends_with(';') => &line[..end],
        _ => line,
    }
}

/// Write a call whose result no line reads before the variable gets another
/// value as a statement: `v2 = f(v1);` is `f(v1);`. The call is made as before.
/// A variable first given its value there is declared where it gets the next
/// one, if that is a statement of the same block. A comment that names the
/// variable (`return /*~ v2 */;`) says what it holds, and reads it.
fn drop_unread_calls(body: &mut [String]) -> bool {
    let found: Vec<usize> = (0..body.len())
        .filter(|&at| called(&body[at]).is_some())
        .collect();
    if found.is_empty() {
        return false;
    }
    // Every line stays, and runs on to the same ones.
    let Some(flow) = Flow::of(body) else {
        return false;
    };
    let mut named: HashMap<String, Vec<usize>> = (found.iter())
        .filter_map(|&at| Some((called(&body[at])?.name.to_owned(), Vec::new())))
        .collect();
    for (at, line) in body.iter().enumerate() {
        for (_, word) in words(line) {
            if let Some(lines) = named.get_mut(word)
                && lines.last() != Some(&at)
            {
                lines.push(at);
            }
        }
    }
    let plain: Vec<String> = body.iter().map(|line| plain_types(line)).collect();
    let mut changed = false;
    for (name, mut lines) in named {
        if lines.iter().any(|&at| takes_address(&body[at], &name)) {
            continue;
        }
        let mut uses = uses_on(&plain, &name, &lines);
        let mut local = false;
        for (&at, used) in &mut uses {
            match use_of(&plain[at], &name) {
                Use::Noted => used.reads = true,
                Use::Declared | Use::Assigned { declares: true, .. } => local = true,
                _ => {}
            }
        }
        // A global's store is no leftover.
        if !local {
            continue;
        }
        // The declaration last: it moves on over the lines left out.
        let (mut index, mut last) = (0, false);
        loop {
            let Some(&at) = lines.get(index) else {
                if last {
                    break;
                }
                (index, last) = (0, true);
                continue;
            };
            let line = body[at].clone();
            let dropped = called(&line)
                .filter(|call| call.name == name && unread_value(&flow, &uses, at))
                .is_some_and(|call| {
                    let start = match call.guarded {
                        true => call.place,
                        false => line.len() - line.trim_start().len(),
                    };
                    if call.declares
                        && !(last
                            && index == 0
                            && declared_next(body, &line[start..call.place], &lines))
                    {
                        return false;
                    }
                    body[at] = format!("{}{}", &line[..start], &line[call.call..]);
                    true
                });
            if dropped {
                uses.remove(&at);
                lines.remove(index);
                changed = true;
            } else {
                index += 1;
            }
        }
    }
    changed
}

/// Declare the variable of `lines`, all that name it, with the type `ty` where
/// the second of them gives it a value; the first gave it one before, in the
/// same block. Whether that is what the second does, or there is none.
fn declared_next(body: &mut [String], ty: &str, lines: &[usize]) -> bool {
    let [at, next, ..] = *lines else {
        return true;
    };
    let indent = |line: &str| line.len() - line.trim_start().len();
    let (depth, given) = (indent(&body[at]), &body[next]);
    let assigns = matches!(
        words(given).next(),
        Some((place, word)) if place == depth && given[place + word.len()..].starts_with(" = ")
    );
    let name = words(given).next().map_or("", |(_, word)| word);
    let whole = matches!(use_of(&plain_types(given), name), Use::Assigned { .. });
    let block = body[at + 1..next].iter().all(|line| {
        line.trim().is_empty()
            || indent(line) >= depth
                && !line.trim_end().ends_with(':')
                && !(indent(line) == depth && line[depth..].starts_with("} else"))
    });
    if !(numbered(name) && indent(given) == depth && assigns && whole && block) {
        return false;
    }
    body[next] = format!("{}{ty}{}", &given[..depth], &given[depth..]);
    true
}

/// `line` without the comments that name `name` as left out.
fn without_noted(line: &str, name: &str) -> String {
    let mut line = line.replace(&format!("return /*~ {name} */;"), "return;");
    for upper in [name.to_owned(), format!("(uint64_t){name}")] {
        line = line.replace(
            &format!("/*~ low byte; upper bits of {upper} kept */"),
            "/*~ low byte */",
        );
    }
    line
}

/// Leave out of the function `lines` what nothing in it reads. No guess:
/// the text computes the same without it.
/// - `v1 = (v2 & 0xffffffffffffff00) | x;`, `mov al, x`, where every reader
///   of `v1` takes its low byte (`(uint8_t)v1`), is `v1 = x;`. So it is where
///   every reader this value reaches does.
/// - `v1 = r8;` goes where no line reads that value of `v1`
///   ([`unread_copies`]).
/// - A variable of the text's own (`v1`) that is only assigned, with values
///   that do nothing else, goes with its assignments. A load stays, since a
///   compiler keeps an unread load only for its effect (a volatile read),
///   unless it is the 128-bit copy of a global the printer made for a
///   vector operation.
/// - `v1 = f();` is `f();` where no line reads that value of `v1`
///   ([`drop_unread_calls`]).
pub(super) fn drop_unread_values(lines: &mut Vec<String>) {
    with_marks(lines, drop_marked_values);
}

fn drop_marked_values(lines: &mut Vec<String>) {
    let Some(at) = super::guesses::declaration(lines) else {
        return;
    };
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return;
    };
    let mut body = lines[at + 1..at + 1 + end].to_vec();
    let own = parameters(&lines[at]);
    let mut changed = false;
    // Narrowing one value can take the last wide reader of another.
    for _ in 0..4 {
        let narrowed = byte_only(&body, &own);
        if narrowed.is_empty() {
            break;
        }
        changed = true;
        for (at, line) in narrowed {
            body[at] = line;
        }
    }
    changed |= forget_noted(&mut body, &own);
    for _ in 0..4 {
        let copies = unread_copies(&body, &own);
        if copies.is_empty() {
            break;
        }
        changed = true;
        for at in copies.into_iter().rev() {
            remove_statement(&mut body, at, &own);
        }
    }
    if !code_behind(&lines[at + 2 + end..]) {
        changed |= drop_unread_calls(&mut body);
        for at in unread_tables(&body, &own).into_iter().rev() {
            changed = true;
            undeclare_or_remove(&mut body, at, &own);
        }
    }
    let unread = never_read(&body, &own);
    if !unread.is_empty() {
        changed = true;
        drop_unread(&mut body, unread, &own);
    }
    if changed {
        if let Some(header) = shorter_header(&lines[at], &lines[at + 1..at + 1 + end], &body) {
            lines[at] = header;
        }
        lines.splice(at + 1..at + 1 + end, body);
    }
}

/// Remove the statement `body[at]`, `v3 = x;` or `T *v3 = x;`, and leave the
/// declaration where another line names the variable.
fn undeclare_or_remove(body: &mut Vec<String>, at: usize, own: &[String]) {
    let line = &body[at];
    let declared = line.split_once(" = ").and_then(|(place, _)| {
        let name = place.rsplit([' ', '*']).next()?;
        let declares = place.trim_start() != name;
        let named =
            (body.iter().enumerate()).any(|(other, line)| other != at && mentions(line, name));
        (declares && named).then(|| format!("{place};"))
    });
    match declared {
        Some(line) => body[at] = line,
        None => remove_statement(body, at, own),
    }
}

/// The declaration `header` without its last parameters, those named by the
/// register they come in, where the body `before` named one of them and the
/// body `after` names none: the header lists what the code reads, and nothing
/// but what is left out did.
fn shorter_header(header: &str, before: &[String], after: &[String]) -> Option<String> {
    let open = header.find('(')?;
    let close = open + header[open..].find(')')?;
    let mut parameters: Vec<&str> = header[open + 1..close].split(", ").collect();
    // The register a [`NOT_READ`] note names is no value of the parameter.
    let named = |body: &[String], name: &str| {
        body.iter().any(|line| {
            mentions(line, name)
                && (!line.contains(NOT_READ) || mentions(&noted_values(line), name))
        })
    };
    let mut dropped = false;
    while let Some(name) = parameters
        .last()
        .and_then(|last| last.split([' ', '*']).next_back())
        && register(name)
        && !named(after, name)
    {
        dropped |= named(before, name);
        parameters.pop();
    }
    let list = if parameters.is_empty() {
        "void".to_owned()
    } else {
        parameters.join(", ")
    };
    dropped.then(|| format!("{}{list}{}", &header[..=open], &header[close..]))
}

/// The lines of the function `lines` whose value [`drop_unread_values`]
/// narrows to the low byte.
pub(crate) fn merged_bytes(lines: &[String]) -> Vec<usize> {
    let lines = &*marked(lines);
    let Some(at) = super::guesses::declaration(lines) else {
        return Vec::new();
    };
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return Vec::new();
    };
    byte_only(&lines[at + 1..at + 1 + end], &parameters(&lines[at]))
        .into_iter()
        .map(|(index, _)| at + 1 + index)
        .collect()
}

/// Leaves out the `return;` a function declared `void` ends with.
pub(super) fn drop_last_return(lines: &mut Vec<String>) {
    let Some(at) = super::guesses::declaration(lines) else {
        return;
    };
    let void = lines[at].starts_with("void ") && !lines[at].starts_with("void *");
    let Some(end) = lines[at..].iter().position(|line| line == "}") else {
        return;
    };
    let last = at + end - 1;
    // A label needs a statement after it.
    if void && last > at + 1 && lines[last] == "    return;" && !lines[last - 1].ends_with(':') {
        lines.remove(last);
    }
}

/// The lines of the function `lines` that [`drop_unread_values`] leaves out
/// whole: assignments of a value that does nothing else to a variable
/// nothing reads, or only such lines do. `references` are the parameters
/// whose types are references, however the declaration spells them.
pub(crate) fn unread_assignments(
    lines: &[String],
    references: &[String],
) -> std::collections::BTreeSet<usize> {
    let mut lines = lines.to_vec();
    super::guesses::write_references(&mut lines, references);
    let lines = &*marked(&lines);
    let mut out = std::collections::BTreeSet::new();
    let Some(at) = super::guesses::declaration(lines) else {
        return out;
    };
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return out;
    };
    let mut body = lines[at + 1..at + 1 + end].to_vec();
    // The declarations of several types on one line are read behind the
    // others, which keep their places.
    for index in 0..body.len() {
        if let Some(own) = super::guesses::several_types(&body[index]) {
            body[index].clear();
            body.extend(own);
        }
    }
    let own = parameters(&lines[at]);
    loop {
        let before = out.len();
        for name in never_read(&body, &own) {
            for (index, line) in body.iter_mut().enumerate() {
                if mentions(line, &name)
                    && let Use::Assigned {
                        condition, value, ..
                    } = use_of(line, &name)
                    && condition.is_empty()
                    && computes(uncast(&value))
                {
                    line.clear();
                    out.insert(at + 1 + index);
                }
            }
        }
        for index in unread_copies(&body, &own) {
            body[index].clear();
            out.insert(at + 1 + index);
        }
        if out.len() == before {
            return out;
        }
    }
}

/// Whether `value`, given to a variable on line `at` of `body`, is the
/// target a jump table gives for the `switch` on the next line: the table's
/// entry for the selector is read to jump there, and by nothing else where
/// the variable is not read.
pub(super) fn jump_target(body: &[String], at: usize, value: &str, own: &[String]) -> bool {
    let Some(selector) = body
        .get(at + 1)
        .and_then(|next| next.trim().strip_prefix("switch ("))
        .and_then(|rest| rest.strip_suffix(") {"))
    else {
        return false;
    };
    let Some((rest, index)) = table_entry(&without_notes(value)) else {
        return false;
    };
    let index_loads = loads(&index, own);
    let index = variables(&index);
    let selected = variables(selector);
    let variable = |word: &&String| numbered(word) || own.contains(word) && !integer_type(word);
    !loads(&rest, own)
        && !index_loads
        && index
            .iter()
            .filter(variable)
            .all(|word| selected.contains(word))
        && index.iter().any(|word| variable(&word))
}

/// Whether `word` is of an integer type's name, as in a cast.
fn integer_type(word: &str) -> bool {
    word.ends_with("_t")
        || matches!(
            word,
            "int" | "unsigned" | "signed" | "char" | "short" | "long" | "bool" | "_Bool"
        )
}

/// `value` with 0 for its only read of a table, and the index read:
/// `g_table[index]`, or, of a table in a code section, whose address prints
/// by its distance from the image's header,
/// `*(uint32_t*)(index * 4 + ((uint64_t)&__ImageBase + 0x1160))`.
fn table_entry(value: &str) -> Option<(String, String)> {
    const BASE: &str = "(uint64_t)&__ImageBase";
    // The first of two tables: `*(uint8_t*)(index + (.. + 0x1160))`, the row
    // of the second for each value.
    if let Some(row) = ["*(uint8_t*)(", "*(uint16_t*)("]
        .iter()
        .find_map(|read| value.strip_prefix(read))
    {
        let scale = if value.starts_with("*(uint16_t*)") {
            " * 2"
        } else {
            ""
        };
        let (index, table) = row
            .strip_suffix(')')?
            .trim_end()
            .strip_suffix(')')?
            .rsplit_once(" + (")?;
        let offset = table.strip_prefix(&format!("{BASE} + 0x"))?;
        let index = index.strip_suffix(scale)?;
        let balanced = index.bytes().try_fold(0i32, |depth, byte| match byte {
            b'(' => Some(depth + 1),
            b')' => (depth > 0).then(|| depth - 1),
            _ => Some(depth),
        });
        return (balanced == Some(0)
            && !offset.is_empty()
            && offset.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| ("0".to_owned(), index.to_owned()));
    }
    let ranges = code_ranges(value);
    if let Some((before, _)) = value.split_once("*(uint32_t*)(") {
        let open = before.len() + "*(uint32_t*)".len();
        let close = closing(value, open, &ranges)?;
        let (index, table) = value[open + 1..close].rsplit_once(" * 4 + ")?;
        let offset = table
            .strip_prefix(&format!("({BASE} + 0x"))?
            .strip_suffix(')')?;
        if offset.is_empty() || !offset.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let rest = format!("{before}0{}", &value[close + 1..]).replace(BASE, "0");
        return Some((rest, index.to_owned()));
    }
    let mut tables = value.match_indices("g_");
    let (Some((from, _)), None) = (tables.next(), tables.next()) else {
        return None;
    };
    let open = value[from..].find('[').map(|open| from + open)?;
    if !identifier(&value[from..open]) {
        return None;
    }
    let mut depth = 0usize;
    let close = value[open..]
        .bytes()
        .enumerate()
        .find_map(|(offset, byte)| {
            match byte {
                b'[' if in_code(&ranges, open + offset) => depth += 1,
                b']' if in_code(&ranges, open + offset) => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(open + offset)
        })?;
    Some((
        format!("{}0{}", &value[..from], &value[close + 1..]),
        value[open + 1..close].to_owned(),
    ))
}

/// Whether `text` is a name the printer makes for a value, `v12`.
fn numbered(text: &str) -> bool {
    text.strip_prefix('v')
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// The identifiers of `line` with where they start, comments included.
fn words(line: &str) -> impl Iterator<Item = (usize, &str)> {
    let start = line.as_ptr() as usize;
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .map(move |word| (word.as_ptr() as usize - start, word))
}

/// The assignments of a merged low byte to a variable every reader takes
/// only the low byte of, by line, narrowed.
fn byte_only(body: &[String], own: &[String]) -> Vec<(usize, String)> {
    let mut merged: Vec<(usize, String, String)> = Vec::new();
    for (at, line) in body.iter().enumerate() {
        if !line.contains(" & 0xffffffffffffff00) | ") {
            continue;
        }
        let Some((_, name)) = line
            .split_once(" = (")
            .and_then(|(before, _)| words(before).last())
        else {
            continue;
        };
        if numbered(name)
            && let Use::Assigned { value, .. } = use_of(line, name)
            && let Some((upper, low)) = byte_merge(&value)
            && pure(upper)
            && !loads(upper, own)
        {
            let narrowed = line.replace(&format!(" = {value};"), &format!(" = {low};"));
            merged.push((at, name.to_owned(), narrowed));
        }
    }
    if merged.is_empty() {
        return Vec::new();
    }
    let mut known: HashMap<String, bool> = HashMap::new();
    let mut named: HashMap<String, Option<HashMap<usize, Line>>> = HashMap::new();
    let mut flow: Option<Option<Flow>> = None;
    merged.retain(|(at, name, _)| {
        let all = *known.entry(name.clone()).or_insert_with(|| {
            let mut readers = body
                .iter()
                .filter(|line| mentions(line, name))
                .filter(|line| matches!(use_of(line, name), Use::Read))
                .peekable();
            readers.peek().is_some() && readers.all(|line| read_as_byte(line, name))
        });
        if all {
            return true;
        }
        if named.len() >= MAX_FOLLOWED {
            return false;
        }
        // The readers of this value alone.
        let Some(uses) = named
            .entry(name.clone())
            .or_insert_with(|| (!address_taken(body, name)).then(|| uses_of(body, name)))
        else {
            return false;
        };
        let Some(flow) = flow.get_or_insert_with(|| Flow::of(body)) else {
            return false;
        };
        readers(flow, uses, *at, |line| read_as_byte(&body[line], name)) == (true, true)
    });
    merged
        .into_iter()
        .map(|(at, _, narrowed)| (at, narrowed))
        .collect()
}

/// Whether every place `line` names `name` in is `(uint8_t)name`.
fn read_as_byte(line: &str, name: &str) -> bool {
    let ranges = code_ranges(line);
    words(line)
        .filter(|(_, word)| *word == name)
        .all(|(at, _)| in_code(&ranges, at) && low_byte_at(line, name, at))
}

/// Whether `name` at `at` of `line` is read as its low byte.
fn low_byte_at(line: &str, name: &str, at: usize) -> bool {
    let after = &line[at + name.len()..];
    // An operator that binds before the cast: `(uint8_t)v1[2]`.
    line[..at].ends_with("(uint8_t)")
        && !after.starts_with(['[', '.', '('])
        && !after.starts_with("->")
}

/// Whether the variable `name` holds a byte as `body` shows it: `Some(true)`
/// when every assignment is a byte and one writes only the low byte of a
/// register, `Some(false)` when every assignment is a byte or the body reads
/// its low byte.
pub(super) fn held_as_byte(body: &[String], name: &str) -> Option<bool> {
    let (mut read, mut merged, mut assigned, mut bytes) = (false, false, false, true);
    for line in body.iter().filter(|line| mentions(line, name)) {
        match use_of(line, name) {
            Use::Assigned { value, .. } => {
                assigned = true;
                if byte_merge(&value).is_some() {
                    merged = true;
                } else if !value.starts_with("(uint8_t)") {
                    bytes = false;
                }
            }
            Use::Read => {
                let ranges = code_ranges(line);
                read |= words(line).any(|(at, word)| {
                    word == name && in_code(&ranges, at) && low_byte_at(line, name, at)
                });
            }
            Use::Declared | Use::Noted => {}
        }
    }
    let bytes = assigned && bytes;
    (bytes || read).then_some(bytes && merged)
}

/// The variables of `body` that are only declared, assigned values that do
/// nothing else, and named in notes.
fn never_read(body: &[String], own: &[String]) -> Vec<String> {
    // How often each is named, and how often where a declaration, an
    // assignment or a note would name it. `use_of` decides on those named
    // nowhere else.
    let mut named: HashMap<&str, (usize, usize)> = HashMap::new();
    for line in body {
        let line = line.as_str();
        for (at, word) in words(line).filter(|(_, word)| numbered(word)) {
            let entry = named.entry(word).or_default();
            entry.0 += 1;
            let after = &line[at + word.len()..];
            entry.1 += usize::from(
                [" = ", ";", ",", " kept */", ")("]
                    .iter()
                    .any(|next| after.starts_with(next)),
            );
        }
    }
    let mut unread: Vec<String> = named
        .into_iter()
        .filter(|(_, (all, own))| all == own)
        .map(|(name, _)| name.to_owned())
        .collect();
    unread.sort_unstable();
    unread.retain(|name| {
        body.iter()
            .enumerate()
            .filter(|(_, line)| mentions(line, name))
            .all(|(at, line)| match use_of(line, name) {
                Use::Read => false,
                Use::Declared | Use::Noted => true,
                // A call is made without its result; a helper's (`_mm_`,
                // `__`) says what the register holds.
                Use::Assigned { value, .. } => {
                    address_only(&value, own)
                        || (computes(bare_value(&value))
                            && (!loads(bare_value(&value), own)
                                || jump_target(body, at, &value, own)))
                        || (single_call(uncast(&value)) && !uncast(&value).starts_with('_'))
                }
            })
    });
    unread
}

/// Whether `value` may read memory, the 128-bit copy of a global aside: a
/// dereference, or a name that is neither a variable of the printer's nor one
/// of the parameters `own`. A division by what may be zero faults like a
/// read, so it counts as one.
pub(super) fn loads(value: &str, own: &[String]) -> bool {
    let value = without_notes(value);
    let global = value
        .strip_prefix("*(uint128_t*)&")
        .or_else(|| value.strip_prefix("(uint128_t)"));
    if global.is_some_and(|name| name.starts_with("g_") && identifier(name)) {
        return false;
    }
    let value = without_addresses(uncast(&value));
    divides(&value)
        || value.contains('[')
        || value.contains("->")
        || unary(&value, '*')
        || variables(&value).iter().any(|word| {
            // The program's own object, whatever its name.
            word.ends_with(OF_PROGRAM)
                || !(of_the_printer(word) && word != "frame"
                    || own.contains(word)
                    || matches!(
                        word.as_str(),
                        "float" | "double" | "__m128" | "__m128d" | "__m128i"
                    ))
        })
}

/// Whether `word` is a whole x86-64 register, as the text names what one
/// holds where the function starts.
fn register(word: &str) -> bool {
    let number = |digits: &str, below: u8| {
        (!digits.starts_with('0') || digits == "0")
            && digits.parse::<u8>().is_ok_and(|number| number < below)
    };
    matches!(
        word,
        "rax" | "rbx" | "rcx" | "rdx" | "rsi" | "rdi" | "rbp" | "rsp" | "r8" | "r9"
    ) || word
        .strip_prefix("r1")
        .is_some_and(|digits| number(digits, 6))
        || word
            .strip_prefix("xmm")
            .is_some_and(|digits| number(digits, 16))
}

/// `value` with `0` for each address of a global, `&g_5000` or
/// `&Shape<int>::vftable`, and of a function, `sub_1000`, and for each place
/// of the function's own frame, `frame.obj_10.f_8`: reading it does nothing
/// another could see.
fn without_addresses(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = 0;
    for (at, word) in words(value) {
        if at < rest {
            continue;
        }
        let framed = word == "frame";
        // `a & b` has a space after the operator.
        let start = if value[..at].ends_with('&') && !value[..at].ends_with("&&") {
            at - 1
        } else if word.starts_with("sub_") || framed {
            at
        } else {
            continue;
        };
        let mut end = name_end(value, at);
        while framed && value[end..].starts_with('.') {
            end = name_end(value, end + 1);
        }
        let after = &value[end..];
        if !after.starts_with(['[', '.', '(']) && !after.starts_with("->") {
            out.push_str(&value[rest..start]);
            out.push('0');
            rest = end;
        }
    }
    out.push_str(&value[rest..]);
    out
}

/// Where the name that starts at `at` of `text` ends, with its scopes and
/// their template arguments: `Shape<int>::vftable`.
fn name_end(text: &str, at: usize) -> usize {
    let ident = |from: usize| {
        text[from..]
            .bytes()
            .position(|byte| !ident_byte(byte))
            .map_or(text.len(), |length| from + length)
    };
    let mut end = ident(at);
    loop {
        let mut next = end;
        if text[next..].starts_with('<') {
            let mut depth = 0usize;
            let close = text[next..].bytes().position(|byte| {
                match byte {
                    b'<' => depth += 1,
                    b'>' => depth -= 1,
                    _ => {}
                }
                depth == 0
            });
            let Some(close) = close else {
                return end;
            };
            next += close + 1;
        }
        if !text[next..].starts_with("::") {
            return end;
        }
        end = ident(next + 2);
    }
}

/// The words of the parameter list of the declaration `header`, but of the
/// parameters that are references: reading one reads memory.
pub(super) fn parameters(header: &str) -> Vec<String> {
    let header = without_notes(header);
    let list = header.split_once('(').map_or("", |(_, list)| list);
    list.split(',')
        .filter(|parameter| !parameter.contains('&'))
        .flat_map(words)
        .map(|(_, word)| word.to_owned())
        .collect()
}

/// The names whose value the function `lines` has without a read of memory
/// another could see: its parameters, the variables its body declares and the
/// functions it takes the address of. Only the printer notes the address of
/// what a name stands for behind the bare name (`less /* 0x5328 */`): an
/// object has a `&` before it, or an `extern` line and no note.
pub(super) fn own_values(lines: &[String]) -> Vec<String> {
    let Some(at) = super::guesses::declaration(lines) else {
        return Vec::new();
    };
    let mut names = parameter_names(&lines[at].replace("(__cdecl *", "(*"));
    for line in lines[at + 1..].iter().filter(|line| *line != "}") {
        names.extend(declared_variables(line).map(str::to_owned));
        for (note, open) in line.match_indices(" /* 0x") {
            let address =
                line[note + open.len()..].trim_start_matches(|c: char| c.is_ascii_hexdigit());
            let before = &line[..note];
            let start = crate::ident::after_last(before, |c: char| {
                !(c.is_ascii_alphanumeric() || c == '_')
            });
            if address.starts_with(" */")
                && identifier(&before[start..])
                && !before[..start].ends_with(['&', '.', '>', ':'])
            {
                names.push(before[start..].to_owned());
            }
        }
    }
    let objects: Vec<&str> = lines.iter().filter_map(|l| declared_object(l)).collect();
    names.retain(|name| !objects.contains(&name.as_str()));
    names.sort_unstable();
    names.dedup();
    names
}

/// The variables `line` declares, `i` of `for (uint32_t i = 0; ...` and `a`,
/// `b` of `uint64_t a, b;`: none where it is any other statement.
fn declared_variables(line: &str) -> impl Iterator<Item = &str> {
    let text = line.trim_start();
    let text = text.strip_prefix("for (").unwrap_or(text);
    let end = text.find(" = ").or_else(|| text.find(';')).unwrap_or(0);
    let list = &text[..end.min(text.find(';').unwrap_or(end))];
    let typed = words(list).count() > 1
        && list
            .bytes()
            .all(|byte| ident_byte(byte) || matches!(byte, b' ' | b'*' | b',' | b'[' | b']'))
        && !words(list).any(|(_, word)| {
            matches!(
                word,
                "return" | "goto" | "else" | "do" | "case" | "extern" | "static"
            )
        });
    list.split(',')
        .filter(move |_| typed)
        .filter_map(|declared| words(declared.split('[').next()?).last())
        .map(|(_, word)| word)
}

/// The names of the parameters the declaration `header` lists, but of those
/// that are references. (`struct item *p` has `p` alone: `item` may be an
/// object of the program.)
pub(super) fn parameter_names(header: &str) -> Vec<String> {
    let header = without_notes(header);
    let list = header.split_once('(').map_or("", |(_, list)| list);
    let mut depth = 0_i32;
    let end = list.find(|c: char| {
        depth += match c {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        depth < 0
    });
    let list = &list[..end.unwrap_or(list.len())];
    let mut depth = 0_i32;
    let mut names = Vec::new();
    for parameter in list.split(|c: char| {
        depth += match c {
            '(' | '<' => 1,
            ')' | '>' => -1,
            _ => 0,
        };
        c == ',' && depth == 0
    }) {
        if parameter.contains('&') {
            continue;
        }
        // `void (*hook)(int)`, `int a[4]`.
        let (kind, name) = match parameter.split_once("(*") {
            Some((kind, name)) => (Some(kind), name.split([')', '[']).next()),
            None => (None, parameter.split('[').next()),
        };
        let found: Vec<&str> = words(name.unwrap_or_default())
            .map(|(_, word)| word)
            .collect();
        // (`void` and `int` name none.)
        if let Some(name) = found.last().filter(|_| kind.is_some() || found.len() > 1) {
            names.push((*name).to_owned());
        }
    }
    names
}

/// Whether an `operator` of `value` may stand before its one operand, as a
/// dereference does: one not between two operands with a space on each side,
/// nor the end of a cast's type, `(void *)`.
fn unary(value: &str, operator: char) -> bool {
    value.match_indices(operator).any(|(at, _)| {
        let after = &value[at + 1..];
        !(value[..at].ends_with(' ') && after.starts_with(' ')) && !after.starts_with(')')
    })
}

/// How a line names a variable.
enum Use {
    /// It declares the variable, with no value.
    Declared,
    /// It is the statement `v = value;`, perhaps declaring `v`, perhaps
    /// under the condition of an `if` on the same line.
    Assigned {
        condition: String,
        value: String,
        declares: bool,
    },
    /// It names it only in a comment that says what is left out: the
    /// value of a `void` function's return ([`plain_returns`]), or the bits
    /// above an argument's low byte (`guesses::byte_arguments`).
    Noted,
    /// Anything else.
    Read,
}

/// Remove the variables of `work` that no line of `body` reads, and then
/// those only their values read. One that is given a value from memory stays
/// whole: with no reader, the load was made for its effect (a volatile read),
/// or the function returns it after all.
fn drop_unread(body: &mut Vec<String>, mut work: Vec<String>, own: &[String]) {
    let mut done: Vec<String> = Vec::new();
    while let Some(name) = work.pop() {
        if done.contains(&name) {
            continue;
        }
        done.push(name.clone());
        let uses: Vec<(usize, Use)> = body
            .iter()
            .enumerate()
            .filter(|(_, line)| mentions(line, &name))
            .map(|(at, line)| (at, use_of(line, &name)))
            .collect();
        // A local variable: a global's store is no leftover.
        let local = uses
            .iter()
            .any(|(_, used)| matches!(used, Use::Declared | Use::Assigned { declares: true, .. }));
        let goes = local
            && uses.iter().all(|(at, used)| match used {
                Use::Read => false,
                Use::Declared | Use::Noted => true,
                Use::Assigned {
                    condition, value, ..
                } => {
                    let only = bare_value(value);
                    (address_only(value, own)
                        || (computes(only)
                            && (!loads(only, own) || jump_target(body, *at, value, own)))
                        || single_call(only))
                        && (condition.is_empty() || guard(condition))
                }
            });
        if !goes {
            continue;
        }
        for (at, used) in uses.into_iter().rev() {
            let line = body[at].clone();
            let indent = &line[..line.len() - line.trim_start().len()];
            match used {
                Use::Read => {}
                Use::Noted => body[at] = without_noted(&line, &name),
                Use::Declared => match without_declared(&line, &name) {
                    Some(rest) => body[at] = rest,
                    None => {
                        body.remove(at);
                    }
                },
                Use::Assigned {
                    condition, value, ..
                } => {
                    let value = bare_value(&value);
                    if address_only(value, own) || computes(value) {
                        if condition.is_empty() || idle(&condition["if ".len()..], own) {
                            remove_statement(body, at, own);
                        } else {
                            body[at] = format!("{indent}{condition} {{");
                            body.insert(at + 1, format!("{indent}}}"));
                        }
                        work.extend(variables(value));
                    } else if condition.is_empty() {
                        body[at] = format!("{indent}{value};");
                    } else {
                        body[at] = format!("{indent}{condition} {value};");
                    }
                }
            }
        }
    }
}

/// Whether testing `condition` does nothing: it calls nothing, reads no
/// memory and divides by nothing that may be zero.
pub(super) fn idle(condition: &str, own: &[String]) -> bool {
    pure(condition) && !loads(condition, own)
}

/// Whether `text` divides by anything but a constant. A name may start like
/// a number the text writes in hexadecimal (`F_count`).
pub(super) fn divides(text: &str) -> bool {
    let bare = without_notes(text);
    [" / ", " % "].iter().any(|operator| {
        bare.match_indices(operator).any(|(at, _)| {
            let by = &bare[at + operator.len()..];
            !by.starts_with(|c: char| c.is_ascii_digit())
                || !by
                    .trim_start_matches("0x")
                    .trim_start_matches('0')
                    .starts_with(|c: char| c.is_ascii_hexdigit())
        })
    })
}

/// Remove the statement `body[at]`, and the arm it was alone in.
fn remove_statement(body: &mut Vec<String>, at: usize, own: &[String]) {
    body.remove(at);
    let Some(open) = at.checked_sub(1) else {
        return;
    };
    let (Some(head), Some(tail)) = (body.get(open), body.get(at)) else {
        return;
    };
    let indent = head[..head.len() - head.trim_start().len()].to_owned();
    // A label needs a statement.
    if head.trim_end().ends_with(':') && tail.trim_start().starts_with('}') {
        body.insert(at, format!("{indent}    ;"));
        return;
    }
    let (head, tail) = (head.trim().to_owned(), tail.trim().to_owned());
    if head == "} else {" && tail == "}" {
        body.remove(open);
    } else if let Some(condition) = head
        .strip_prefix("if (")
        .and_then(|rest| rest.strip_suffix(") {"))
        && closing(&head, "if ".len(), &code_ranges(&head)) == Some(head.len() - ") {".len())
    {
        if tail == "} else {" {
            body[open] = format!("{indent}if ({}) {{", negated(condition));
            body.remove(at);
        } else if tail == "}" && idle(condition, own) {
            body.remove(at);
            remove_statement(body, open, own);
        }
    }
}

/// `condition` false: `a != b` for `a == b` and the other way round, which
/// holds for floating-point operands and NaNs too.
pub(super) fn negated(condition: &str) -> String {
    if identifier(condition) {
        return format!("!{condition}");
    }
    if let Some(name) = condition.strip_prefix('!').filter(|name| identifier(name)) {
        return name.to_owned();
    }
    let ranges = code_ranges(condition);
    if condition.starts_with("!(") && closing(condition, 1, &ranges) == Some(condition.len() - 1) {
        return condition[2..condition.len() - 1].to_owned();
    }
    let mut depth = 0usize;
    let mut found = None;
    for (at, byte) in condition.bytes().enumerate() {
        if !in_code(&ranges, at) {
            continue;
        }
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            b'=' | b'!'
                if condition[at..].starts_with("== ") || condition[at..].starts_with("!= ") =>
            {
                if found.is_some() {
                    return format!("!({condition})");
                }
                found = Some(at);
            }
            // The address of something.
            b'&' if !condition[at + 1..].starts_with([' ', '&'])
                && !condition[..at].ends_with('&') => {}
            // Another operator of the same or a lower precedence.
            b'&' | b'|' | b'?' | b'^' => return format!("!({condition})"),
            _ => {}
        }
    }
    match found {
        Some(at) => {
            let other = if condition[at..].starts_with("==") {
                "!="
            } else {
                "=="
            };
            format!("{}{other}{}", &condition[..at], &condition[at + 2..])
        }
        None => format!("!({condition})"),
    }
}

/// Whether `text` is `if (...)`, the whole of it.
fn guard(text: &str) -> bool {
    text.starts_with("if (")
        && closing(text, "if ".len(), &code_ranges(text)) == Some(text.len() - 1)
}

/// Whether `line` names `name`, in code or in a comment.
/// Where the code of `line` names `name`.
pub(super) fn places(line: &str, name: &str) -> Vec<usize> {
    identifier_places(line, name, &code_ranges(line))
}

pub(super) fn mentions(line: &str, name: &str) -> bool {
    line.match_indices(name).any(|(at, _)| {
        !line[..at].bytes().next_back().is_some_and(ident_byte)
            && !line[at + name.len()..]
                .bytes()
                .next()
                .is_some_and(ident_byte)
    })
}

fn use_of(line: &str, name: &str) -> Use {
    let count = |line: &str| words(line).filter(|(_, word)| *word == name).count();
    match count(line) {
        0 => return Use::Read,
        _ if count(&without_noted(line, name)) == 0 => return Use::Noted,
        1 => {}
        _ => return Use::Read,
    }
    let ranges = code_ranges(line);
    let places = identifier_places(line, name, &ranges);
    let [place] = places[..] else {
        return Use::Read;
    };
    let text = line.trim_start();
    let mut start = line.len() - text.len();
    if text.starts_with("if (") {
        let Some(close) = closing(line, start + "if ".len(), &ranges) else {
            return Use::Read;
        };
        if place < close {
            return Use::Read;
        }
        start = close + 1;
    }
    let condition = line[..start].trim().to_owned();
    let before = line[start..place].trim_start();
    let after = &line[place + name.len()..];
    let (before, after) = match function_pointer(before, after) {
        Some(value) => ("auto ", value),
        None => (before, after),
    };
    let Some(statement) = after.trim_end().strip_suffix(';') else {
        return Use::Read;
    };
    // Nothing, or a type and other names of the same declaration. `*v = x`
    // writes through the variable.
    if !before
        .bytes()
        .all(|byte| ident_byte(byte) || matches!(byte, b' ' | b'*' | b','))
        || before.starts_with('*')
        || before.split([' ', '*', ',']).any(|word| {
            matches!(
                word,
                "return" | "goto" | "else" | "do" | "case" | "extern" | "static"
            )
        })
    {
        return Use::Read;
    }
    if let Some(value) = statement.strip_prefix(" = ") {
        // One statement, no other variable declared with it.
        if before.contains(',')
            || value.trim().is_empty()
            || top_level(value, b',')
            || top_level(value, b';')
            || top_level(value, b'=')
        {
            return Use::Read;
        }
        return Use::Assigned {
            condition,
            value: value.to_owned(),
            declares: !before.is_empty(),
        };
    }
    let declares = !before.is_empty()
        && condition.is_empty()
        && statement
            .bytes()
            .all(|byte| ident_byte(byte) || matches!(byte, b' ' | b'*' | b','));
    if declares { Use::Declared } else { Use::Read }
}

/// ` = f(x);` of `int (__cdecl *v1)(int, int) = f(x);`, which declares a
/// pointer to a function: `before` its name and `after` it.
fn function_pointer<'a>(before: &str, after: &'a str) -> Option<&'a str> {
    let (returned, convention) = before.strip_suffix('*')?.rsplit_once('(')?;
    let plain = |byte: u8| ident_byte(byte) || matches!(byte, b' ' | b'*');
    let parameters = after.strip_prefix(")(")?;
    let close = parameters.find(") = ")?;
    (returned.trim_end().bytes().next_back().is_some_and(plain)
        && returned.bytes().all(plain)
        && !returned.starts_with('*')
        && !matches!(returned.trim_end(), "return" | "else" | "do" | "case")
        && convention.trim().bytes().all(ident_byte)
        && !parameters[..close].contains([';', '=']))
    .then(|| &parameters[close + 1..])
}

/// Whether `byte` stands in the code of `text` outside brackets, `==` and
/// its like aside.
fn top_level(text: &str, wanted: u8) -> bool {
    let ranges = code_ranges(text);
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    for (at, &byte) in bytes.iter().enumerate() {
        if !in_code(&ranges, at) {
            continue;
        }
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ if depth == 0 && byte == wanted => {
                let comparison = wanted == b'='
                    && (bytes.get(at + 1) == Some(&b'=')
                        || at > 0 && matches!(bytes[at - 1], b'=' | b'!' | b'<' | b'>'));
                if !comparison {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// The declaration `line` without `name`: `None` when it declares nothing
/// else.
fn without_declared(line: &str, name: &str) -> Option<String> {
    let indent = &line[..line.len() - line.trim_start().len()];
    let list = line.trim().strip_suffix(';')?;
    let mut names: Vec<&str> = list.split(", ").collect();
    let first = names.first()?.rfind([' ', '*'])?;
    // `uint64_t *` before the first name, and the `*` of that name.
    let head = &names[0][..=first];
    let ty = head.trim_end_matches('*');
    let own = &names[0][ty.len()..];
    names[0] = own;
    names.retain(|declared| declared.trim_start_matches('*') != name);
    (!names.is_empty()).then(|| format!("{indent}{ty}{};", names.join(", ")))
}

/// `text` without the casts in front: `(uint64_t)f(x)` is `f(x)`.
fn uncast(text: &str) -> &str {
    let mut text = text.trim();
    while text.starts_with('(') {
        let Some(close) = text.find(')') else {
            break;
        };
        let inner = &text[1..close];
        let ty = inner.trim_end_matches([' ', '*']);
        let known = ty.starts_with("struct ")
            || (ty == "void" && inner.ends_with('*'))
            || matches!(ty, "float" | "double" | "__m128" | "__m128d" | "__m128i")
            || ((ty.starts_with("int") || ty.starts_with("uint")) && ty.ends_with("_t"));
        if !known
            || !inner
                .bytes()
                .all(|byte| ident_byte(byte) || matches!(byte, b' ' | b'*'))
        {
            break;
        }
        let rest = text[close + 1..].trim_start();
        if rest.is_empty() {
            break;
        }
        text = rest;
    }
    text
}

/// `text` without the casts in front, those to pointers of any type too:
/// `(struct Node<int,2> *)&v1->next` is `&v1->next`.
fn bare_value(text: &str) -> &str {
    let mut text = text;
    loop {
        let less = uncast(unpointed(text));
        if less.len() == text.len() {
            return less;
        }
        text = less;
    }
}

fn identifier(text: &str) -> bool {
    text.bytes()
        .next()
        .is_some_and(|byte| !byte.is_ascii_digit())
        && text.bytes().all(ident_byte)
        && !text.is_empty()
}

/// [`pure`], or an entry of a table of the image ([`table_entry`]), whose
/// address `pure` would take for a call's argument.
pub(super) fn computes(value: &str) -> bool {
    pure(value)
        || table_entry(&without_notes(value))
            .is_some_and(|(rest, index)| pure(&rest) && pure(&index))
}

/// Whether `text` computes a value and does nothing else: it calls nothing
/// but intrinsics on values (`_mm_srli_si128(v1, 4)`).
fn pure(text: &str) -> bool {
    let mut bare = without_notes(text);
    while let Some(at) = bare.find("_mm_") {
        let end = bare[at..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map_or(bare.len(), |length| at + length);
        if ["load", "store", "stream", "fence", "prefetch", "csr"]
            .iter()
            .any(|word| bare[at..end].contains(word))
        {
            return false;
        }
        // `0+(...)`: brackets after an operator, not a call.
        bare.replace_range(at..end, "0+");
    }
    // Nor do the helpers between a number and its bits do anything.
    for helper in super::fold_loads::BIT_HELPERS {
        bare = bare.replace(&format!("{helper}("), "0+(");
    }
    // A cast before a bracket, `(uint64_t)(x)`, is no call either.
    for ty in [
        "uint8_t",
        "uint16_t",
        "uint32_t",
        "uint64_t",
        "uint128_t",
        "int8_t",
        "int16_t",
        "int32_t",
        "int64_t",
        "float",
        "double",
        "__m128",
        "__m128d",
        "__m128i",
    ] {
        bare = bare.replace(&format!("({ty})"), "0+");
    }
    commentable(&bare)
}

/// `text` without the parentheses around the whole of it, as a call through
/// a pointer that ends the function has them: `((*f)(x))`.
pub(super) fn unwrapped(text: &str) -> &str {
    let whole = |text: &str| {
        text.len() > 2
            && text.starts_with('(')
            && closing(text, 0, &code_ranges(text)) == Some(text.len() - 1)
    };
    let mut text = text;
    while whole(text) {
        text = &text[1..text.len() - 1];
    }
    text
}

/// Whether `text` is one call and nothing around it: it ends with the `)`
/// of its arguments, and no operator stands outside brackets.
pub(super) fn single_call(text: &str) -> bool {
    let bare = without_notes(text);
    let bare = bare.trim();
    let ranges = code_ranges(bare);
    let mut depth = 0usize;
    let mut open = None;
    for (at, byte) in bare.bytes().enumerate() {
        if !in_code(&ranges, at) {
            if depth == 0 {
                return false;
            }
            continue;
        }
        match byte {
            b'(' | b'[' | b'{' => {
                if depth == 0 {
                    open = Some(at);
                }
                depth += 1;
            }
            b')' | b']' | b'}' => {
                let Some(less) = depth.checked_sub(1) else {
                    return false;
                };
                depth = less;
            }
            _ if depth > 0 => {}
            _ if ident_byte(byte) || matches!(byte, b':' | b'~' | b'.') => {}
            b'-' if bare[at..].starts_with("->") => {}
            b'>' if at > 0 && bare[..at].ends_with('-') => {}
            _ => return false,
        }
    }
    depth == 0
        && bare.ends_with(')')
        && open.is_some_and(|open| {
            open > 0
                && bare[..open]
                    .bytes()
                    .next_back()
                    .is_some_and(|byte| ident_byte(byte) || byte == b')')
        })
}

/// The identifiers of `text` that may be variables.
fn variables(text: &str) -> Vec<String> {
    let bare = without_notes(text);
    bare.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| identifier(word))
        .map(str::to_owned)
        .collect()
}
