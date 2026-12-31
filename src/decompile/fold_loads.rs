//! Loads and floating-point slots used once, in the expression that uses
//! them (the readable view).
//!
//! `float v3 = rcx[3]; ... rdx[4] = v3 * rcx[2];` is `rdx[4] = rcx[3] *
//! rcx[2];`. The load moves down to its use, so between the two only
//! statements stand that call nothing and write no memory the load may read;
//! the load still runs once. A compiler has no instruction that loads and
//! doubles: `2.0f * q[3]` is a load and `addss x, x`, whose `(v3 + v3)` is
//! printed as the product, the same value for every number.
//!
//! `uint32_t v1 = rcx->field_8; sub_1000(v1);` is `sub_1000(rcx->field_8);`:
//! the arguments of a call are computed before it runs. Beside a call C does
//! not say which comes first, so there the variable stays, as it does where
//! it is declared with another type than what is loaded.
//!
//! `frame.slot_160 = a * b; frame.slot_160 = frame.slot_160 + c * d;` is one
//! sum: nothing reads the first store but the second statement.
//!
//! `float v3 = a->z + b->z; q->z = v3 * -0.5f;` is `q->z = (a->z + b->z) *
//! -0.5f;`: a sum used once is no different. One that reads memory passes no
//! store and stands in no arm that may not run; one of variables alone passes
//! stores. It keeps its brackets unless C groups the line the same without
//! them, so the operations and their order are the same.
//!
//! A store in the function's own frame changes nothing another pointer reads
//! while the frame's address is known to nobody: `float v4 = a->x + b->x;
//! frame.obj_8.x = v3; frame.obj_8.y = v4;` has the sum in the last store. The
//! first statement that gives a part of the frame to anything, or may, ends
//! that.
//!
//! Where an exception runs other code in the frame (`__except`, `__finally`,
//! a landing pad), a load that faults leaves the frame to it as it is then:
//! no load moves past a store there, and no store goes.

use std::collections::{BTreeMap, BTreeSet};

use super::scan::Scan;
use super::stack_arrays::{Body, is_type, matching, operators, word, words};

/// No line gets longer than this by what it takes in.
const LONGEST: usize = 160;

/// What a comment says of the table of a virtual call that the call does not
/// pass ([`super::guesses`]), before its name.
const TABLE_NOTE: &str = "not passed: table pointer";

/// Functions whose value depends on their arguments alone.
const PURE: [&str; 4] = ["sqrtf", "sqrt", "fabsf", "fabs"];

/// What calls nothing of the program, though it is spelled as a call.
pub(super) const HARMLESS: [&str; 8] = [
    PURE[0],
    PURE[1],
    PURE[2],
    PURE[3],
    BIT_HELPERS[0],
    BIT_HELPERS[1],
    BIT_HELPERS[2],
    BIT_HELPERS[3],
];

/// The helpers of the text between a number and its bits, which call nothing.
pub(crate) const BIT_HELPERS: [&str; 4] = [
    "__float_bits",
    "__float_from_bits",
    "__double_bits",
    "__double_from_bits",
];

/// The members of the structures the text defines, with their types.
type Structures = BTreeMap<String, BTreeMap<String, String>>;

/// What a load reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place<'t> {
    /// A member of the function's own frame.
    Frame(&'t str),
    /// Something a parameter the function never writes points at, which no
    /// pointer into its own frame is.
    Caller,
    Unknown,
    /// No memory: a value of variables nothing takes the address of.
    Nothing,
}

struct Text<'l> {
    body: Body<'l>,
    structures: Structures,
    /// Whether `frame` is the function's own frame.
    frame: bool,
    /// Whether the function is entered by a call, with a frame no one knows.
    entered: bool,
    /// Whether an exception may run other code in that frame.
    guarded: bool,
    /// The lines behind the body: what an exception runs.
    behind: &'l [String],
    /// The parameters nothing writes, of a function entered by a call.
    parameters: Vec<String>,
    /// The types of the parameters that are references.
    references: BTreeMap<String, String>,
    /// The lines that name each identifier.
    named: BTreeMap<String, BTreeSet<usize>>,
    /// How often the lines name each identifier in code and comments.
    mentions: BTreeMap<String, usize>,
    /// The objects of the program the text declares (`extern`) and their
    /// types.
    globals: BTreeMap<String, String>,
    /// Whether a load moved past a statement that reads memory too.
    passed_load: bool,
}

/// Puts what is used once into its use. `entered` says that the function is
/// entered by a call, so that its frame is its own, and `frame` that the
/// variable `frame` is the structure declared for it: the program may call
/// an object of its own so. `guarded` says that an exception may run other
/// code in that frame.
pub(super) fn apply(lines: &mut Vec<String>, entered: bool, frame: bool, guarded: bool) {
    let Some(declaration) = super::guesses::declaration(lines) else {
        return;
    };
    let mut stored = lines.clone();
    let mut dropped = vec![false; lines.len()];
    let Some(mut text) = Text::of(lines, declaration, entered, frame, guarded) else {
        return;
    };
    let range = super::stack_objects::routine(lines, declaration);
    for at in range.clone() {
        if let Some((to, line)) = text.accumulated(&stored, at) {
            text.replace(&mut stored, &mut dropped, at, to, line);
        }
    }
    for at in range {
        let taken = text
            .used_once(&stored, at)
            .or_else(|| text.only_noted(&stored, at))
            .or_else(|| text.computed_once(&stored, at));
        if let Some((to, line)) = taken {
            text.replace(&mut stored, &mut dropped, at, to, line);
        }
    }
    let passed = text.passed_load;
    if dropped.contains(&true) {
        let mut dropped = dropped.into_iter();
        stored.retain(|_| dropped.next() != Some(true));
        *lines = stored;
    }
    let told = |line: &String| line.contains(super::load_order::CLAUSE);
    if passed && super::load_order::shows_threads(lines) && !lines.iter().any(told) {
        super::guesses::say(lines, super::load_order::CLAUSE);
    }
}

fn structures(lines: &[String]) -> Structures {
    let mut found = Structures::new();
    let mut open: Option<String> = None;
    for line in lines {
        if let Some(name) = line
            .strip_suffix(" {")
            .filter(|name| name.starts_with("struct ") && !name.contains('('))
        {
            open = Some(name.to_owned());
        } else if line.starts_with('}') {
            open = None;
        } else if let Some(name) = &open
            && let Some((ty, member)) = line.trim().trim_end_matches(';').rsplit_once(' ')
        {
            let stars = member.len() - member.trim_start_matches('*').len();
            let (stars, member) = member.split_at(stars);
            found
                .entry(name.clone())
                .or_default()
                .insert(member.to_owned(), format!("{ty}{stars}"));
        }
    }
    found
}

/// Where comments of `line` say that a call does not pass the table `name`:
/// each place of the name with the space before it.
fn table_notes(line: &str, name: &str) -> Vec<std::ops::Range<usize>> {
    let note = format!("{TABLE_NOTE} {name}");
    (Scan::of(line).comments())
        .flat_map(|comment| {
            let text = &line[comment.clone()];
            (text.match_indices(&note))
                .map(|(at, _)| at + note.len())
                .filter(|&end| !text[end..].bytes().next().is_some_and(word))
                .map(|end| comment.start + end - name.len() - 1..comment.start + end)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// `line` without what stands at `places`, the last of them first.
fn without(line: &str, places: &[std::ops::Range<usize>]) -> String {
    let mut text = line.to_owned();
    for place in places.iter().rev() {
        text.replace_range(place.clone(), "");
    }
    text
}

fn number(ty: &str) -> bool {
    matches!(ty, "float" | "double")
}

/// Whether a load of the type `ty` is the value the variable has: a number,
/// or a pointer.
fn loaded(ty: &str) -> bool {
    number(ty)
        || ty.ends_with('*') && is_type(ty)
        || ty.strip_prefix("u").unwrap_or(ty).starts_with("int")
            && matches!(
                crate::classes::fields::spelling_bytes(ty),
                Some(1 | 2 | 4 | 8)
            )
}

/// The number of the type `ty` that `text` spells: `0.5f` is a `float`.
fn constant(text: &str, ty: &str) -> bool {
    let digits = match ty {
        "float" => text.strip_suffix('f'),
        _ => Some(text),
    };
    text.starts_with(|c: char| c.is_ascii_digit())
        && !text.starts_with("0x")
        && text.contains(['.', 'e'])
        && digits.is_some_and(|digits| digits.parse::<f64>().is_ok())
}

/// How tight the reader of a value between `before` and `after` binds:
/// nothing (0), a comparison, a sum or a product, as [`operators`] ranks them.
/// The right operand of a sum is one that binds tighter than it; the left one
/// is computed first without brackets as with them.
fn reader(before: &str, after: &str) -> u8 {
    const TIGHT: u8 = 11;
    let (left, right) = (before.trim_end(), after.trim_start());
    let ends = |all: &[&str]| all.iter().any(|end| left.ends_with(end));
    let starts = |all: &[&str]| all.iter().any(|start| right.starts_with(start));
    let compares = [" <", " >", " <=", " >=", " ==", " !=", " &&", " ||"];
    let first = if ends(&compares) {
        8
    } else if ends(&[" =", " +=", " -=", " *=", " /=", "(", ","]) || left.trim_start() == "return" {
        0
    } else if before.ends_with(' ') && ends(&[" +", " -"]) {
        10
    } else {
        TIGHT
    };
    let last = if right.starts_with([')', ';', ',']) {
        0
    } else if compares
        .iter()
        .any(|compare| right.starts_with(compare.trim_start()))
    {
        8
    } else if starts(&["+ ", "- "]) {
        9
    } else if starts(&["* ", "/ "]) {
        10
    } else {
        TIGHT
    };
    first.max(last)
}

/// `uint64_t *` and `uint64_t*` as one.
fn spelled(ty: &str) -> String {
    let base = ty.trim_end_matches(['*', ' ']);
    let stars = ty[base.len()..].matches('*').count();
    format!("{base}{}", "*".repeat(stars))
}

/// Whether `code` calls nothing whose value or effect is not that of its
/// arguments, and steps nothing.
fn calls_nothing(code: &str) -> bool {
    Scan::of(code).acts_on_nothing(&HARMLESS)
}

/// Whether `code` takes the address of the variable `name`: `&rcx->field_8`
/// and `&rcx[1]` are ones of what it points at.
pub(super) fn addressed(code: &str, name: &str) -> bool {
    words(code)
        .filter(|&(_, found)| found == name)
        .any(|(at, _)| {
            let after = &code[at + name.len()..];
            code[..at].ends_with('&') && !after.starts_with("->") && !after.starts_with('[')
        })
}

/// The pointer a store in `rcx->field_8` or `rcx[3]` goes through.
/// `rcx->field_8[3]` and `rcx[1][2]` go through one read from memory.
fn through(target: &str) -> Option<&str> {
    let end = target.bytes().position(|byte| !word(byte))?;
    let (name, rest) = target.split_at(end);
    let once = if let Some(member) = rest.strip_prefix("->") {
        member.bytes().all(|byte| word(byte) || byte == b'.')
    } else {
        rest.starts_with('[') && matching(rest, 0) == Some(rest.len() - 1)
    };
    (once && !name.is_empty()).then_some(name)
}

/// Whether the value the statement `code` assigns or tests reads memory
/// through a pointer.
fn reads_memory(code: &str) -> bool {
    let value = code.split_once(" = ").map_or(code, |(_, value)| value);
    value.contains("->") || value.contains("*(") || value.contains('[')
}

/// Whether two member paths name different bytes.
fn apart(one: &str, other: &str) -> bool {
    let inside = |outer: &str, inner: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    !inside(one, other) && !inside(other, one)
}

/// Where `name` is in `code`, as a whole path.
fn places(code: &str, name: &str) -> Vec<usize> {
    code.match_indices(name)
        .map(|(at, _)| at)
        .filter(|&at| {
            let before = code[..at].bytes().next_back();
            let after = &code[at + name.len()..];
            before.is_none_or(|byte| !word(byte) && byte != b'.')
                && !after.starts_with(['.', '['])
                && after.bytes().next().is_none_or(|byte| !word(byte))
        })
        .collect()
}

impl<'l> Text<'l> {
    fn of(
        lines: &'l [String],
        declaration: usize,
        entered: bool,
        frame: bool,
        guarded: bool,
    ) -> Option<Text<'l>> {
        let body = Body::of(lines, declaration)?;
        let head = Scan::of(&lines[declaration]).code();
        let list = head.split_once('(').map_or("", |(_, list)| list);
        let parameters = list
            .trim_end_matches(") {")
            .split(',')
            .filter(|parameter| !parameter.contains('&'))
            .filter_map(|parameter| words(parameter).last())
            .map(|(_, name)| name.to_owned())
            .filter(|name| {
                entered
                    && !body.code.iter().any(|code| addressed(code, name))
                    && !(declaration + 1..lines.len()).any(|line| body.writes(line, name))
            })
            .collect();
        let references = list
            .trim_end_matches(") {")
            .split(',')
            .filter_map(|parameter| parameter.trim().split_once('&'))
            .filter(|(ty, name)| {
                !name.is_empty()
                    && name.bytes().all(word)
                    && ty
                        .bytes()
                        .all(|byte| word(byte) || matches!(byte, b' ' | b':'))
            })
            .map(|(ty, name)| (name.to_owned(), ty.trim_end().to_owned()))
            .collect();
        let mut named: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        for (at, code) in body.code.iter().enumerate() {
            for (_, name) in words(code).filter(|(_, name)| body.locals.contains(*name)) {
                named.entry(name.to_owned()).or_default().insert(at);
            }
        }
        let mut mentions: BTreeMap<String, usize> = BTreeMap::new();
        for line in &lines[declaration..] {
            let scan = Scan::of(line);
            let noted = scan.comments().flat_map(|note| words(&line[note]));
            for (_, name) in scan.words().chain(noted) {
                *mentions.entry(name.to_owned()).or_default() += 1;
            }
        }
        let globals = (body.code.iter())
            .filter_map(|code| code.trim().strip_prefix("extern ")?.strip_suffix(';'))
            // Not `(*g_2000)(int)`.
            .filter(|global| !global.contains('('))
            .flat_map(|global| {
                // `uint32_t g_2000, *g_2004, g_3000[]`
                let mut names = global.split(", ");
                let first = names.next().unwrap_or_default();
                let at = first.find(['*', '[']).unwrap_or(first.len());
                let base = first[..at].trim_end();
                let base = match at < first.len() && first[at..].starts_with('*') {
                    true => base,
                    false => base.rsplit_once(' ').map_or("", |(base, _)| base),
                };
                std::iter::once(first[base.len()..].trim_start())
                    .chain(names)
                    .filter(|name| name.trim_start_matches('*').bytes().all(word))
                    .map(|name| {
                        let own = name.trim_start_matches('*');
                        let stars = &name[..name.len() - own.len()];
                        (own.to_owned(), format!("{base}{stars}"))
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|(name, _)| !body.locals.contains(name))
            .collect();
        Some(Text {
            named,
            mentions,
            globals,
            frame,
            entered,
            guarded,
            behind: &lines[super::stack_objects::routine(lines, declaration).end..],
            references,
            structures: structures(&lines[..declaration]),
            body,
            parameters,
            passed_load: false,
        })
    }

    fn replace(
        &mut self,
        stored: &mut [String],
        dropped: &mut [bool],
        from: usize,
        to: usize,
        line: String,
    ) {
        self.passed_load |= reads_memory(&self.body.code[from])
            && (self.body.code[from + 1..to].iter()).any(|code| reads_memory(code));
        self.body.code[to] = Scan::of(&line).code();
        stored[to] = line;
        let moved = std::mem::take(&mut self.body.code[from]);
        for (_, name) in words(&moved) {
            if let Some(lines) = self.named.get_mut(name) {
                lines.remove(&from);
                lines.insert(to);
            }
        }
        dropped[from] = true;
    }

    /// Whether `name` is a variable the text declares. What only looks like
    /// one (`v5` of `double &v5`, or a global) is memory.
    fn own(&self, name: &str) -> bool {
        self.body.locals.contains(name)
    }

    /// `frame.slot_18` or `frame.obj_28.f_8`, with nothing after it.
    fn member_path(&self, text: &str) -> bool {
        self.frame
            && text.strip_prefix("frame.").is_some_and(|path| {
                path.split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(word))
            })
    }

    /// The type of the number `load` reads, and where from: `rcx[3]`,
    /// `*rcx`, `v1->field_8`, `frame.slot_18` or `*(float*)(v2 + 0x18)`.
    fn load<'t>(&self, load: &'t str) -> Option<(String, Place<'t>)> {
        let of = |name: &str| {
            if self.parameters.iter().any(|known| known == name) {
                Place::Caller
            } else {
                Place::Unknown
            }
        };
        let plain = |index: &str| {
            !index.is_empty()
                && !index.contains(['*', '[', '.', '"', '\'', '&', ',', '=', '?', '(', ')'])
                && !index.contains("->")
        };
        if self.member_path(load) {
            let mut at = self
                .structures
                .iter()
                .find(|(name, _)| name.starts_with("struct frame_"))?
                .1;
            let mut parts = load.split('.').skip(1).peekable();
            while let Some(part) = parts.next() {
                let ty = at.get(part)?;
                if parts.peek().is_none() {
                    return loaded(ty).then(|| (ty.clone(), Place::Frame(load)));
                }
                at = self.structures.get(ty)?;
            }
            return None;
        }
        if let Some(rest) = load.strip_prefix("*(") {
            let close = matching(load, 1)?;
            let ty = load[2..close].strip_suffix('*')?.trim_end();
            let address = &load[close + 1..];
            // `*(uint64_t**)v2` or `*(uint64_t*)(v2 + 8)`
            let named = !address.is_empty() && address.bytes().all(word);
            let whole = (named || address.starts_with('('))
                && (named || matching(address, 0) == Some(address.len() - 1))
                && !address.contains(['[', '.', '"', '?', '&', '=', ','])
                && (!number(ty)
                    || !address.contains("->")
                        && !address.contains("*(")
                        && !address.contains("(*"))
                && !address.contains("rsp")
                && calls_nothing(address);
            return (loaded(ty) && whole && !rest.is_empty())
                .then(|| (ty.to_owned(), Place::Unknown));
        }
        if load.starts_with('(') {
            // `(uint32_t *)g_2000`: the same address.
            let close = matching(load, 0)?;
            let (ty, value) = (&load[1..close], &load[close + 1..]);
            if !loaded(ty) || !ty.ends_with('*') || value.starts_with('(') {
                return None;
            }
            let (read, place) = self.load(value)?;
            let whole = read.ends_with('*') || matches!(read.as_str(), "uint64_t" | "int64_t");
            return whole.then(|| (ty.to_owned(), place));
        }
        let pointed = |name: &str| {
            let ty = self.body.types.get(name)?.strip_suffix('*')?.trim_end();
            Some(ty.to_owned())
        };
        if let Some(ty) = self.globals.get(load) {
            return loaded(ty).then(|| (ty.clone(), Place::Unknown));
        }
        if let Some(name) = load.strip_prefix('*') {
            return pointed(name)
                .filter(|ty| loaded(ty))
                .map(|ty| (ty, of(name)));
        }
        if let Some((name, member)) = load.split_once("->") {
            let members = self.structures.get(&pointed(name)?)?;
            let ty = members.get(member)?;
            return loaded(ty).then(|| (ty.clone(), of(name)));
        }
        let (name, index) = load.strip_suffix(']')?.split_once('[')?;
        let ty = pointed(name)?;
        (loaded(&ty) && plain(index)).then(|| (ty, of(name)))
    }

    /// Whether `load` is a member of an object whose type the text names and
    /// does not lay out: `q.z`, `rcx->origin.x`, `matrix.m[0][2]`. Such a
    /// member is printed as itself only where it has the type its reader
    /// has; one of another type is `*(float*)&q.n` (`types::present`).
    fn member_of_known(&self, load: &str) -> bool {
        let Some(end) = load.bytes().position(|byte| !word(byte)) else {
            return false;
        };
        let (name, mut path) = load.split_at(end);
        let Some(ty) = self
            .references
            .get(name)
            .or_else(|| self.body.types.get(name))
        else {
            return false;
        };
        let of = ty
            .strip_prefix("const ")
            .unwrap_or(ty)
            .trim_end_matches(['*', '&', ' ']);
        if of.is_empty()
            || number(of)
            || crate::classes::fields::spelling_bytes(of).is_some()
            || self.structures.contains_key(of)
            || !path.starts_with(['.', '-'])
        {
            return false;
        }
        while !path.is_empty() {
            let member = path.strip_prefix("->").or_else(|| path.strip_prefix('.'));
            let end = if let Some(member) = member {
                let length = member.bytes().take_while(|&byte| word(byte)).count();
                if length == 0 {
                    return false;
                }
                path.len() - member.len() + length
            } else if path.starts_with('[')
                && let Some(close) = matching(path, 0)
                && close > 1
                && path[1..close].bytes().all(word)
            {
                close + 1
            } else {
                return false;
            };
            path = &path[end..];
        }
        true
    }

    /// The type of `expression` where it is one of numbers of that type
    /// alone.
    fn numeric(&self, expression: &str) -> Option<String> {
        let expression = expression.trim();
        let found = operators(expression)?;
        if found.is_empty() {
            if expression.starts_with('(') && matching(expression, 0) == Some(expression.len() - 1)
            {
                return self.numeric(&expression[1..expression.len() - 1]);
            }
            if let Some(ty) = self.body.types.get(expression) {
                return number(ty).then(|| ty.clone());
            }
            if let Some(digits) = expression.strip_suffix('f')
                && digits.starts_with(|c: char| c.is_ascii_digit())
                && !digits.starts_with("0x")
                && digits.parse::<f64>().is_ok()
            {
                return Some("float".to_owned());
            }
            return self.load(expression).map(|(ty, _)| ty);
        }
        let mut start = 0;
        let mut ty: Option<String> = None;
        for (at, operator) in found
            .iter()
            .map(|&(at, operator, _)| (at, operator))
            .chain(std::iter::once((expression.len(), "")))
        {
            if !matches!(operator, "+" | "-" | "*" | "/" | "") {
                return None;
            }
            let operand = self.numeric(&expression[start..at])?;
            if ty.get_or_insert_with(|| operand.clone()) != &operand {
                return None;
            }
            start = at + operator.len();
        }
        ty
    }

    /// Whether the statement at `line` runs before a load of `place` that
    /// names `names` as well as after it.
    fn passes(&self, line: usize, names: &[&str], place: Place) -> bool {
        let code = self.body.code[line].trim();
        if code.is_empty() {
            return true;
        }
        let Some(statement) = code.strip_suffix(';') else {
            return false;
        };
        if statement.contains(';') || !calls_nothing(statement) {
            return false;
        }
        let mut parts: Vec<&str> = statement.split(" = ").collect();
        if parts.len() == 1 {
            // `float v1, v2;`
            return statement.split(", ").enumerate().all(|(at, part)| {
                let name = words(part).last().map_or("", |(_, name)| name);
                self.own(name) && (at == 0 || part.trim_start_matches('*') == name)
            }) && statement.contains(' ')
                && statement
                    .bytes()
                    .all(|byte| word(byte) || matches!(byte, b' ' | b'*' | b','))
                && !["return", "goto"]
                    .iter()
                    .any(|word| statement.starts_with(word));
        }
        parts.pop();
        parts.iter().all(|target| {
            let name = words(target).last().map_or("", |(_, name)| name);
            let declares = target.strip_suffix(name).is_some_and(|ty| {
                ty.is_empty() || ty.ends_with([' ', '*']) && !ty.contains(['(', '['])
            });
            if self.own(name) && declares && !target.starts_with('*') {
                // `home_18` and `local_18` are slots of the frame.
                let seen = self.guarded
                    && (!super::copies::numbered(name)
                        || super::copies::named_in(self.behind, name));
                return !names.contains(&name) && !self.body.addressed.contains(name) && !seen;
            }
            if self.guarded {
                return false;
            }
            // A store.
            let through = through(target);
            match place {
                Place::Frame(path) => {
                    self.member_path(target) && apart(path, target)
                        || through
                            .is_some_and(|name| self.parameters.iter().any(|known| known == name))
                }
                Place::Caller => self.member_path(target),
                // `if (v1 > 2) v2 = 1;` stores in a variable as well.
                Place::Nothing => words(target).all(|(_, name)| !names.contains(&name)),
                Place::Unknown => false,
            }
        })
    }

    /// Whether the statement at `line`, which reads a variable at `start`,
    /// leaves what `names` spell and what a load of `place` reads as it is
    /// until then: `if (v3 > 2 || (v2 = rcx[1]) > 2 || v1 > 3)` gives `v2` a
    /// value first. An assignment inside an expression counts wherever it is,
    /// since C orders few operands; one the statement ends with comes last. An
    /// address among the arguments (`f(&v2, v1)`) is used by the call alone,
    /// after all of them are read.
    fn settled(&self, line: usize, start: usize, names: &[&str], place: Place) -> bool {
        let code = self.body.code[line].as_str();
        let lead = code.len() - code.trim_start().len();
        // What is behind a condition runs after it.
        let (from, code) = match code[lead..].find('(') {
            Some(open) if ["if ", "switch "].contains(&&code[lead..lead + open]) => {
                let Some(close) = matching(code, lead + open) else {
                    return false;
                };
                (lead + open, &code[..close])
            }
            _ => (lead, code),
        };
        let bytes = code.as_bytes();
        // The start of the operand in each bracket that is open.
        let mut open = vec![from];
        let mut assigned = false;
        for at in from..bytes.len() {
            match bytes[at] {
                b'(' | b'[' | b'{' => open.push(at + 1),
                b')' | b']' | b'}' => {
                    open.pop();
                    if open.is_empty() {
                        return false;
                    }
                }
                // `v2 = r8, v3 = v1`, but not `pair<int,int> *v3 = v1`.
                b',' if open.len() == 1 && assigned => return false,
                b',' | b'?' | b':' | b'|' | b'&' if bytes.get(at + 1) != Some(&b'=') => {
                    if let Some(operand) = open.last_mut() {
                        *operand = at + 1;
                    }
                }
                b'=' => {
                    let before = bytes[at - 1];
                    let shift = at > 1 && matches!(&bytes[at - 2..at], b"<<" | b">>");
                    if bytes.get(at + 1) == Some(&b'=')
                        || matches!(before, b'=' | b'!')
                        || matches!(before, b'<' | b'>') && !shift
                    {
                        continue;
                    }
                    let operand = open
                        .last_mut()
                        .map(|operand| std::mem::replace(operand, at + 1));
                    assigned |= open.len() == 1;
                    // The statement's own: `rcx[v1] = v2 = v1`.
                    if open.len() == 1 && (at < start || operand == Some(from)) {
                        continue;
                    }
                    let target = operand.map_or("", |operand| &code[operand..at]);
                    let target = target.trim_end_matches(|sign: char| {
                        sign.is_ascii_punctuation() && !matches!(sign, ')' | ']' | '_')
                    });
                    let target = target.trim();
                    let own = target.bytes().all(word) && self.own(target);
                    let known = match own {
                        true => !self.body.addressed.contains(target),
                        // A store is nothing to a value of variables.
                        false => matches!(place, Place::Nothing),
                    };
                    if !known
                        || target.is_empty()
                        || words(target).any(|(_, name)| names.contains(&name))
                    {
                        return false;
                    }
                }
                _ => {}
            }
        }
        true
    }

    /// Whether `value` at the line `at`, which names `names` and reads
    /// `place`, is the same at the line `to`.
    fn reaches(
        &self,
        stored: &[String],
        (at, to): (usize, usize),
        value: &str,
        names: &[&str],
        place: Place,
    ) -> bool {
        let mut hidden = None;
        (at + 1..to).all(|line| {
            self.passes(line, names, place)
                || self.stores_in_frame(line, value)
                    && *hidden.get_or_insert_with(|| self.frame_is_hidden(stored, at, to))
        })
    }

    /// Whether the statement at `line` only stores in a member of the frame of
    /// which `value` reads no part.
    fn stores_in_frame(&self, line: usize, value: &str) -> bool {
        let code = self.body.code[line].trim();
        let Some((targets, _)) = code
            .strip_suffix(';')
            .and_then(|statement| statement.rsplit_once(" = "))
        else {
            return false;
        };
        // Two members of one object may be those of a union.
        let object = |path: &str| path.split('.').nth(1).map(str::to_owned);
        let read: Vec<Option<String>> = self.frame_paths(value).map(object).collect();
        self.entered
            && !self.guarded
            && !read.contains(&None)
            && calls_nothing(code)
            && !["rsp", "rbp", "stack_"].iter().any(|it| value.contains(it))
            && targets
                .split(" = ")
                .all(|target| self.member_path(target) && !read.contains(&object(target)))
    }

    /// The paths `code` names in the frame, `frame` alone where it names all
    /// of it.
    fn frame_paths<'c>(&self, code: &'c str) -> impl Iterator<Item = &'c str> {
        self.frame_places(code).map(|(_, path)| path)
    }

    /// [`Self::frame_paths`], and where each starts.
    fn frame_places<'c>(&self, code: &'c str) -> impl Iterator<Item = (usize, &'c str)> {
        words(code)
            .filter(|&(at, name)| name == "frame" && !code[..at].ends_with(['.', '>']))
            .map(|(at, _)| {
                let end = code[at..]
                    .bytes()
                    .position(|byte| !word(byte) && byte != b'.')
                    .map_or(code.len(), |end| at + end);
                (at, &code[at..end])
            })
    }

    /// Whether nothing that ran before the line `to`, in whose block the line
    /// `at` stands, knows an address in the frame.
    fn frame_is_hidden(&self, stored: &[String], at: usize, to: usize) -> bool {
        let label = |code: &String| {
            code.trim().split_once(':').is_some_and(|(name, rest)| {
                !rest.starts_with(':') && name != "default" && name.bytes().all(word)
            })
        };
        // What stands below runs before it as well where the code goes back.
        let mut open = self.body.inside[at];
        let mut again = self.body.code.iter().any(label);
        while let Some(line) = open {
            let code = self.body.code[line].trim();
            again |= !["if (", "} else", "switch ("]
                .iter()
                .any(|start| code.starts_with(start));
            open = self.body.inside[line];
        }
        let end = if again { self.body.code.len() } else { to };
        (0..end).all(|line| self.hides_frame(&self.body.code[line], &stored[line]))
    }

    /// Whether the statement `code`, shown as `line`, gives no address in the
    /// frame away: it names numbers there alone, and none to a call, which may
    /// take a reference.
    fn hides_frame(&self, code: &str, line: &str) -> bool {
        let code = code.trim();
        if ["rsp", "rbp", "stack_", "__asm"]
            .iter()
            .any(|name| code.contains(name))
        {
            return false;
        }
        let calls = !calls_nothing(code);
        // An argument the text is not sure of.
        if calls && line.contains('?') {
            return false;
        }
        if code.starts_with("struct frame_") || self.frame_paths(code).next().is_none() {
            return true;
        }
        let assigned = code
            .strip_suffix(';')
            .and_then(|statement| statement.rsplit_once(" = "));
        // An array in an object the text does not lay out is its address:
        // `frame.pos.x` is a number where it is computed with as one, or
        // where a variable of a number takes it.
        let number_of = |path: &str| {
            assigned.is_some_and(|(targets, value)| {
                let taken = |target: &str| {
                    let name = words(target).last().map_or("", |(_, name)| name);
                    let ty = match self.load(target) {
                        Some((ty, _)) => Some(ty),
                        None => self.body.types.get(name).cloned(),
                    };
                    // Eight bytes hold an address.
                    ty.is_some_and(|ty| {
                        number(&ty)
                            || crate::classes::fields::spelling_bytes(&ty)
                                .is_some_and(|bytes| bytes < 8)
                    })
                };
                targets.split(" = ").any(|target| target == path)
                    || if value == path {
                        targets.split(" = ").all(taken)
                    } else {
                        self.computes(value, "float") || self.computes(value, "double")
                    }
            })
        };
        !calls
            && self.frame_places(code).all(|(at, path)| {
                let before = &code[..at];
                // `*(uint64_t*)&frame.pos.x`
                let read = before.strip_suffix("*)&").is_some_and(|before| {
                    before.rfind('(').is_some_and(|open| {
                        before[..open].ends_with('*')
                            && before[open + 1..]
                                .bytes()
                                .all(|byte| word(byte) || byte == b' ')
                    })
                });
                path.contains('.')
                    && !code[at + path.len()..].starts_with(['[', '-'])
                    && (read
                        || !before.ends_with('&')
                            && (self.load(path).is_some()
                                || self.object_in_frame(path) && number_of(path)))
            })
    }

    /// The line `at` loads a table that nothing but the comment of a virtual
    /// call names (`o->__vftable->f(o /*~ not passed: table pointer v1 */)`
    /// reads it itself): the line of the call, without the name.
    fn only_noted(&self, stored: &[String], at: usize) -> Option<(usize, String)> {
        let code = self.body.code[at].trim();
        let (target, load) = code.strip_suffix(';')?.split_once(" = ")?;
        let (_, name) = words(target).last()?;
        let ty = target.strip_suffix(name)?.trim_end();
        if !ty.ends_with('*')
            || !is_type(ty)
            || !self.own(name)
            || !super::literals::generated_name(name)
            || stored[at].trim() != code
            || !load.ends_with("->__vftable")
            || !calls_nothing(load)
            || self.named.get(name)?.iter().any(|&line| line != at)
        {
            return None;
        }
        // A load that is not needed is none, whatever runs in between; the
        // call is the next thing that names the table.
        let (to, notes) = (at + 1..stored.len())
            .map(|line| (line, table_notes(&stored[line], name)))
            .find(|(_, notes)| !notes.is_empty())?;
        (self.mentions.get(name) == Some(&(notes.len() + 1)))
            .then(|| (to, without(&stored[to], &notes)))
    }

    /// The line `at` is a load into a variable used once: the line that uses
    /// it, with the load in it.
    fn used_once(&self, stored: &[String], at: usize) -> Option<(usize, String)> {
        let code = self.body.code[at].trim();
        let (target, load) = code.strip_suffix(';')?.split_once(" = ")?;
        let (_, name) = words(target).last()?;
        let ty = target.strip_suffix(name)?.trim_end();
        if !loaded(ty)
            || !self.own(name)
            // A name of the program's says something.
            || !super::literals::generated_name(name)
            || stored[at].trim() != code
            || self.body.types.get(name).is_none_or(|known| known != ty)
            || self.body.addressed.contains(name)
        {
            return None;
        }
        let (read, place) = match self.load(load) {
            Some(read) => read,
            None if number(ty) && self.member_of_known(load) => (ty.to_owned(), Place::Unknown),
            None => return None,
        };
        // `int32_t v1 = rcx->field_8;` of a member declared unsigned: what
        // reads the variable reads `(int32_t)rcx->field_8`.
        let signed = ty == "int32_t" && read == "uint32_t";
        if spelled(&read) != spelled(ty) && !signed {
            return None;
        }
        let uses: Vec<(usize, usize)> = self
            .named
            .get(name)?
            .iter()
            .copied()
            .filter(|&line| line != at)
            .flat_map(|line| {
                words(&self.body.code[line])
                    .filter(|&(_, word)| word == name)
                    .map(move |(start, _)| (line, start))
            })
            .collect();
        let &(to, start) = uses.first()?;
        let old = &stored[to];
        // `(*v1[2])(rcx /*~ not passed: table pointer v1 */)` has the load
        // of the table in it then.
        let noted = table_notes(old, name).len();
        // Or another comment tells of it.
        if self.body.writes(to, name) || self.mentions.get(name) != Some(&(uses.len() + noted + 1))
        {
            return None;
        }
        // The load runs whichever way a condition before it turns out.
        let code = &self.body.code[to];
        if ["&&", "||", " ? "]
            .iter()
            .any(|choice| code.get(..start).is_none_or(|left| left.contains(choice)))
        {
            return None;
        }
        let new = match uses[..] {
            [_] => {
                let before = &old[..start];
                if before.ends_with(['&', '/', '.', '>', ':']) {
                    return None;
                }
                let after = &old[start + name.len()..];
                if signed {
                    // `(uint32_t)v1` is the load as it is declared.
                    let new = match before.strip_suffix("(uint32_t)") {
                        Some(before) => format!("{before}{load}{after}"),
                        None => format!("{before}(int32_t){load}{after}"),
                    };
                    return self.moved(stored, (at, to, start), (name, load), place, (old, new));
                }
                // `v1->field_8` of `v1 = *(struct s *)(rcx + 8)`.
                let next = code[start + name.len()..].trim_start();
                if load.starts_with(['*', '('])
                    && (next.starts_with("->") || next.starts_with(['[', '.', '(']))
                {
                    format!("{before}({load}){after}")
                } else {
                    format!("{before}{load}{after}")
                }
            }
            // Of integers the sum is one: the product with `2.0` is a
            // number, and out of its range no integer at all.
            [_, (line, second)] if line == to && number(ty) => {
                let twice = format!("({name} + {name})");
                let open = start.checked_sub(1)?;
                if !old[open..].starts_with(&twice) || second != start + name.len() + 3 {
                    return None;
                }
                let (before, after) = (&old[..open], &old[open + twice.len()..]);
                let two = if ty == "float" { "2.0f" } else { "2.0" };
                let first = ["= ", " + ", " - ", "(", ", ", "return "]
                    .iter()
                    .any(|left| before.ends_with(left));
                let last = [" *", " /", " +", " -", ")", ";", ","]
                    .iter()
                    .any(|right| after.starts_with(right));
                if first && last {
                    format!("{before}{load} * {two}{after}")
                } else {
                    format!("{before}({load} * {two}){after}")
                }
            }
            _ => return None,
        };
        let new = match noted {
            0 => new,
            _ => without(&new, &table_notes(&new, name)),
        };
        self.moved(stored, (at, to, start), (name, load), place, (old, new))
    }

    /// The line `to`, now `new` and before `old`, when the load of the line
    /// `at` into the variable may run there, at `start`.
    fn moved(
        &self,
        stored: &[String],
        (at, to, start): (usize, usize, usize),
        (name, load): (&str, &str),
        place: Place<'_>,
        (old, new): (&str, String),
    ) -> Option<(usize, String)> {
        if new.trim_end().len() > LONGEST.max(old.len()) || !self.takes(at, to, Some(name)) {
            return None;
        }
        let names: Vec<&str> = words(load).map(|(_, name)| name).collect();
        if !self.settled(to, start, &names, place) {
            return None;
        }
        self.reaches(stored, (at, to), load, &names, place)
            .then_some((to, new))
    }

    /// The line `at` computes a number into a variable read once: the line
    /// that reads it, with the expression in it.
    fn computed_once(&self, stored: &[String], at: usize) -> Option<(usize, String)> {
        let code = self.body.code[at].trim();
        let (target, value) = code.strip_suffix(';')?.split_once(" = ")?;
        let (_, name) = words(target).last()?;
        let ty = target.strip_suffix(name)?.trim_end();
        let bare = value.trim().trim_start_matches('-');
        if self.guarded
            || !number(ty)
            || !self.own(name)
            || !super::literals::generated_name(name)
            || self.body.types.get(name).is_none_or(|known| known != ty)
            || self.body.addressed.contains(name)
            || self.mentions.get(name) != Some(&2)
            // Another matter, whose name may say something.
            || constant(bare, "float")
            || constant(bare, "double")
            || [" = ", " ? ", "volatile"].iter().any(|it| value.contains(it))
            || !calls_nothing(value)
            || !self.computes(value, ty)
        {
            return None;
        }
        let place = if self.reads_nothing(value) {
            Place::Nothing
        } else {
            Place::Unknown
        };
        let (to, start) = (self.named.get(name)?.iter())
            .filter(|&&line| line != at)
            .find_map(|&line| {
                let mut found = words(&self.body.code[line]).filter(|&(_, word)| word == name);
                found.next().map(|(start, _)| (line, start))
            })?;
        let code = &self.body.code[to];
        let (before, after) = (code.get(..start)?, code.get(start + name.len()..)?);
        if self.body.writes(to, name)
            || before.ends_with(['&', '/', '.', '>', ':'])
            || !self.takes(at, to, Some(name))
        {
            return None;
        }
        let choice = ["&&", "||", " ? "].iter().any(|it| before.contains(it));
        if place == Place::Unknown && (choice || code.matches(" = ").count() > 1) {
            return None;
        }
        let names: Vec<&str> = words(value).map(|(_, name)| name).collect();
        if !self.settled(to, start, &names, place) {
            return None;
        }
        if (at + 1..to).any(|line| self.body.code[line].contains("volatile"))
            || !self.reaches(stored, (at, to), value, &names, place)
        {
            return None;
        }
        // As shown, with its comments.
        let shown = &stored[at];
        let from = self.body.code[at].find(" = ")? + 3;
        let shown = shown.get(from..)?.trim_end();
        let shown = shown.strip_suffix(';')?.trim();
        if Scan::of(shown).code().trim() != value.trim() {
            return None;
        }
        let binds = operators(value)?
            .iter()
            .map(|&(_, _, binds)| binds)
            .min()
            .unwrap_or(if value.starts_with('-') { 10 } else { u8::MAX });
        let brackets = binds < reader(before, after);
        let old = &stored[to];
        let (before, after) = (&old[..start], &old[start + name.len()..]);
        let new = if brackets {
            format!("{before}({shown}){after}")
        } else {
            format!("{before}{shown}{after}")
        };
        (new.trim_end().len() <= LONGEST.max(old.len())).then_some((to, new))
    }

    /// Whether every operation of `expression` is one of numbers of the type
    /// `ty`, and so its value. A member of an object whose type the text does
    /// not lay out has the type its reader has ([`Self::member_of_known`]).
    fn computes(&self, expression: &str, ty: &str) -> bool {
        let expression = expression.trim();
        let Some(found) = operators(expression) else {
            return false;
        };
        if !found.is_empty() {
            let mut start = 0;
            return found
                .iter()
                .map(|&(at, operator, _)| (at, operator))
                .chain(std::iter::once((expression.len(), "")))
                .all(|(at, operator)| {
                    let operand = &expression[start.min(at)..at];
                    start = at + operator.len();
                    matches!(operator, "+" | "-" | "*" | "/" | "") && self.computes(operand, ty)
                });
        }
        if let Some(rest) = expression.strip_prefix('-') {
            return self.computes(rest, ty);
        }
        if expression.starts_with('(')
            && let Some(close) = matching(expression, 0)
        {
            let inner = &expression[1..close];
            return if close == expression.len() - 1 {
                self.computes(inner, ty)
            } else {
                inner == ty
            };
        }
        if let Some(open) = expression.find('(')
            && matching(expression, open) == Some(expression.len() - 1)
            && HARMLESS.contains(&&expression[..open])
        {
            let gives = match &expression[..open] {
                "sqrtf" | "fabsf" | "__float_from_bits" => "float",
                "sqrt" | "fabs" | "__double_from_bits" => "double",
                _ => return false,
            };
            return gives == ty;
        }
        if constant(expression, ty) {
            return true;
        }
        match self.body.types.get(expression) {
            Some(known) => known == ty,
            None => match self.load(expression) {
                Some((read, _)) => read == ty,
                None => {
                    self.member_of_known(expression)
                        || self.object_in_frame(expression)
                        || expression
                            .strip_prefix("*(")
                            .and_then(|rest| rest.split_once("*)"))
                            .is_some_and(|(read, _)| read.trim_end() == ty)
                }
            },
        }
    }

    /// Whether `load` is a member of an object of the frame whose type the
    /// text does not lay out: `frame.right.z`.
    fn object_in_frame(&self, load: &str) -> bool {
        let mut parts = load.split('.').skip(1);
        let of = parts
            .next()
            .filter(|_| self.member_path(load))
            .and_then(|member| {
                let mut frames = self.structures.iter();
                let frame = frames.find(|(name, _)| name.starts_with("struct frame_"))?;
                frame.1.get(member)
            });
        of.is_some_and(|ty| {
            ty.starts_with("struct ")
                && ty.bytes().all(|byte| word(byte) || byte == b' ')
                && !self.structures.contains_key(ty)
        }) && parts.next().is_some()
    }

    /// Whether `value` reads no memory: it is one of numbers and of variables
    /// and parameters that no pointer reaches.
    fn reads_nothing(&self, value: &str) -> bool {
        !value.contains(['[', '&', '"', '\'', '{'])
            && !value.contains("->")
            && value
                .match_indices('*')
                .all(|(at, _)| value[..at].ends_with(' ') && value[at + 1..].starts_with(' '))
            && words(value).all(|(at, name)| {
                let after = &value[at + name.len()..];
                !after.starts_with('.')
                    && !value[..at].ends_with('.')
                    // `home_18` and `local_18` are slots of the frame.
                    && (self.own(name)
                        && super::copies::numbered(name)
                        && !self.body.addressed.contains(name)
                        || self.parameters.iter().any(|known| known == name)
                        || HARMLESS.contains(&name) && after.starts_with('(')
                        || crate::classes::fields::spelling_bytes(name).is_some())
            })
    }

    /// Whether `to` is one statement, or an `if`, after `at` in its block
    /// that evaluates what it names before it has any effect: calls nothing,
    /// or one function with `name` among its arguments.
    fn takes(&self, at: usize, to: usize, name: Option<&str>) -> bool {
        let code = self.body.code[to].trim();
        let one = match code.strip_suffix(';') {
            Some(statement) => !statement.contains(';'),
            None => {
                (code.starts_with("if (") || code.starts_with("switch (")) && code.ends_with(") {")
            }
        };
        // `if (v1) return v2;`: what is behind the condition may not run.
        let behind = |start: usize| {
            code.starts_with("if (") && matching(code, 3).is_none_or(|close| start > close)
        };
        let given = |name: &str| {
            let calls = Scan::of(code).calls(&HARMLESS);
            let places = words(code).filter(|(_, word)| *word == name);
            places.map(|(start, _)| start).all(|start| {
                !behind(start)
                    && match calls.as_deref() {
                        Some([]) => true,
                        Some([call]) => call.contains(&start),
                        _ => false,
                    }
            }) && !code.contains("++")
                && !code.contains("--")
        };
        to > at
            && one
            && self.body.inside[at] == self.body.inside[to]
            && !["for (", "while (", "do ", "}", "goto ", "case ", "else"]
                .iter()
                .any(|start| code.starts_with(start))
            && match name {
                Some(name) => given(name),
                None => calls_nothing(code),
            }
    }

    /// The line `at` stores a number in a slot of the frame that the next
    /// store in it alone reads: the line of that store, with the value of
    /// the first in it.
    fn accumulated(&self, stored: &[String], at: usize) -> Option<(usize, String)> {
        let code = self.body.code[at].trim();
        let (slot, value) = code.strip_suffix(';')?.split_once(" = ")?;
        if self.guarded || !self.member_path(slot) || value.contains(" = ") {
            return None;
        }
        let (ty, place) = self.load(slot)?;
        if self.numeric(value)? != ty {
            return None;
        }
        let names: Vec<&str> = words(value).map(|(_, name)| name).collect();
        // What the statements between and the second one read lies outside
        // the frame, or is another of its members.
        let elsewhere = |line: usize| {
            let code = self.body.code[line].trim();
            let Some((_, value)) = code
                .strip_suffix(';')
                .and_then(|code| code.split_once(" = "))
            else {
                return code.is_empty();
            };
            self.reads_apart(value, slot)
        };
        let to = (at + 1..self.body.code.len().min(at + 9)).find(|&line| {
            !places(&self.body.code[line], slot).is_empty() || !self.moves(line, &names, place)
        })?;
        if !(at + 1..to).all(elsewhere) || !self.takes(at, to, None) {
            return None;
        }
        let next = &self.body.code[to];
        let [first, second] = places(next, slot)[..] else {
            return None;
        };
        let head = first + slot.len();
        let right = next[head..]
            .strip_prefix(" = ")?
            .trim_end()
            .strip_suffix(';')?;
        if !next[..first].trim().is_empty() || right.contains(" = ") {
            return None;
        }
        let rest = right.replacen(slot, "0.0f", 1);
        if !self.reads_apart(&rest, slot) {
            return None;
        }
        // `right` starts with the slot, a term or the first factor of one.
        let shown = &stored[at];
        let from = shown.find(" = ")? + 3;
        let value = shown[from..].trim_end().strip_suffix(';')?;
        let after = &stored[to][second + slot.len()..];
        let leads = second == head + 3
            && (after.starts_with(" + ") || after.starts_with(" - "))
            && operators(right)?.iter().all(|&(_, _, binds)| binds >= 9);
        let old = &stored[to];
        let new = if leads {
            format!("{}{value}{after}", &old[..second])
        } else {
            format!("{}({value}){after}", &old[..second])
        };
        (new.len() <= LONGEST.max(old.len())).then_some((to, new))
    }

    /// Whether a store in a slot of the frame moves down past the statement
    /// at `line`, which only gives a variable a value.
    fn moves(&self, line: usize, names: &[&str], place: Place) -> bool {
        let code = self.body.code[line].trim();
        let target = code.split_once(" = ").map_or("", |(target, _)| target);
        let name = words(target).last().map_or("", |(_, name)| name);
        code.is_empty() || self.own(name) && self.passes(line, names, place)
    }

    /// Whether every load of the expression `value` reads other bytes than
    /// the slot `slot`, as far as its spelling shows.
    fn reads_apart(&self, value: &str, slot: &str) -> bool {
        let Some(found) = operators(value) else {
            return false;
        };
        let value = value.trim();
        if found.is_empty() {
            if value.starts_with('(') && matching(value, 0) == Some(value.len() - 1) {
                return self.reads_apart(&value[1..value.len() - 1], slot);
            }
            if value.bytes().all(|byte| word(byte) || byte == b'.') && !value.contains("frame") {
                return true;
            }
            return match self.load(value) {
                Some((_, Place::Frame(path))) => apart(path, slot),
                Some((_, Place::Caller)) => true,
                _ => false,
            };
        }
        let mut start = 0;
        found
            .iter()
            .map(|&(at, operator, _)| (at, operator.len()))
            .chain(std::iter::once((value.len(), 0)))
            .all(|(at, length)| {
                let operand = &value[start.min(at)..at];
                start = at + length;
                self.reads_apart(operand, slot)
            })
    }
}
