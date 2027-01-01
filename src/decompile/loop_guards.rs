//! A loop whose first test stands in front of it as an `if` of its own (the
//! `--readable` view, a part of [`super::equal_ends`]).
//!
//! `for (v = 0; v < n; v++) S` is compiled as a test of the first values and a
//! loop that tests behind its body. `loop_forms` takes such a guard away where
//! the code says that both tests read the same. Here the text does:
//!
//! ```c
//! if (n > 0) { v = 0; do { S; v = v + 1; } while (v < n); }
//! ```
//!
//! is
//!
//! ```c
//! for (v = 0; v < n; v = v + 1) { S; }
//! ```
//!
//! With the start of `v` written into the test of the loop, it has to be the
//! guard, operand by operand, and C has to compare both in the same type
//! ([`Names::equal`]). Then every way makes the tests it made, and runs `S` as
//! often. What stands in front of the loop runs also where the loop does not:
//! only assignments to variables nothing else in the function names, whose
//! address nobody takes, of values without a load outside the frame, a call
//! or a division.

use super::guesses::{code_ranges, identifier_places};
use super::jump_tests::{compared, condition, is_type, kind_of, listed, one, reads_only};
use super::tail_copies::{
    Item, Kind, Path, declared, declares, lists, names, one_statement, printed, word,
};

/// Where the `if` stands, and the function's first line.
pub(super) struct Place<'a> {
    pub tree: &'a Vec<Item>,
    pub path: &'a Path,
    pub index: usize,
    pub header: &'a str,
}

/// `v = e;` in front of a loop.
struct Start<'a> {
    name: &'a str,
    kind: String,
    value: &'a str,
}

/// What stands for the `if` at `place` where it is the guard of a loop.
pub(super) fn apart(place: &Place<'_>) -> Option<Vec<Item>> {
    let item = super::tail_copies::list_at(place.tree, place.path).get(place.index)?;
    let Item::If {
        head,
        then_,
        else_: None,
        ..
    } = item
    else {
        return None;
    };
    let (
        Item::Block {
            kind: Kind::Loop,
            head: first,
            body,
            close,
        },
        before,
    ) = then_.split_last()?
    else {
        return None;
    };
    let guard = condition(head)?;
    let test = (close.strip_prefix("} while ("))?.strip_suffix(");")?;
    if first != "do" {
        return None;
    }
    let starts = place.starts(item, before)?;
    if !starts.is_empty() {
        let named = |start: &Start<'_>| count(guard, start.name) > 0;
        if !reads_only(guard) || starts.iter().any(named) {
            return None;
        }
    }
    if guard != test
        && !(Names {
            place,
            starts: &starts,
        })
        .equal(guard, test)
    {
        return None;
    }
    let mut out = before.to_vec();
    let mut body = body.clone();
    let head = match counted(&starts, test, &body) {
        Some((start, step)) => {
            let (Item::Line(start), Item::Line(step)) = (out.remove(start), body.remove(step))
            else {
                return None;
            };
            format!("for ({start} {test}; {})", step.strip_suffix(';')?)
        }
        None => format!("while ({test})"),
    };
    out.push(Item::Block {
        kind: Kind::Loop,
        head,
        body,
        close: "}".to_owned(),
    });
    Some(out)
}

/// How often the code of `text` names `name`.
fn count(text: &str, name: &str) -> usize {
    identifier_places(text, name, &code_ranges(text)).len()
}

/// Whether `value` has no load through a pointer, no call, no division and no
/// remark.
fn computed(value: &str) -> bool {
    let called = |at: usize| {
        value[..at].ends_with(|last: char| last.is_ascii_alphanumeric() || "_])>".contains(last))
            // (`(uint64_t)(a + b)`)
            && !(value[..at].rfind('('))
                .is_some_and(|open| is_type(value[open + 1..at].trim_end_matches(')').trim_end()))
    };
    reads_only(value)
        && !["->", "::", "[", "/", "%", "\"", "'", "?"]
            .iter()
            .any(|sign| value.contains(sign))
        && value.match_indices('(').all(|(at, _)| !called(at))
        // `a * b` and `(T *)p`, and not `*p`.
        && (value.match_indices('*')).all(|(at, _)| value[at + 1..].starts_with([' ', ')', '*']))
}

/// The variable a statement gives a value computed from others.
fn given(item: &Item) -> Option<(&str, &str)> {
    let Item::Line(text) = item else {
        return None;
    };
    let (name, value) = text.strip_suffix(';')?.split_once(" = ")?;
    (one_statement(text) && computed(value)).then_some((name, value))
}

/// Whether `list` has a `continue;` of the loop around it.
fn continues(list: &[Item]) -> bool {
    list.iter().any(|item| match item {
        Item::Line(text) => word(text, "continue"),
        Item::Block {
            kind: Kind::Loop | Kind::Once,
            ..
        } => false,
        _ => lists(item).into_iter().any(|inner| continues(inner)),
    })
}

/// Whether `text` names what the list `body` itself declares, a variable or a
/// type. Outside `body` that name is unknown, or another variable.
fn names_own(body: &[Item], text: &str) -> bool {
    body.iter().any(|item| {
        let kind = match item {
            Item::Block {
                kind: Kind::Type,
                head,
                ..
            } => head.trim_end_matches(['{', ' ']).rsplit(' ').next(),
            _ => None,
        };
        (declares(item).iter().map(String::as_str).chain(kind)).any(|name| count(text, name) > 0)
    })
}

/// The start and the step that a `for` has in its head, as indices into
/// `starts` and `body`. Both may trade places with what stands behind them,
/// which reads and writes other variables, and the step names nothing that
/// `body` declares.
fn counted(starts: &[Start<'_>], test: &str, body: &[Item]) -> Option<(usize, usize)> {
    if continues(body) {
        return None;
    }
    let steps = (body.iter().enumerate().rev()).map_while(|(at, item)| Some((at, given(item)?)));
    let mut behind: Vec<(&str, &str)> = Vec::new();
    for (at, (name, value)) in steps {
        let start = starts.iter().position(|start| start.name == name);
        if let Some(start) = start
            && count(test, name) > 0
            && count(value, name) > 0
            && at > 0
            && !matches!(body[at - 1], Item::Label(_) | Item::Case(_))
        {
            let later = &starts[start + 1..];
            // `v = v + 1`
            let plain =
                (value.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))).all(|word| {
                    word.is_empty()
                        || word == name
                        || word.starts_with(|first: char| first.is_ascii_digit())
                });
            let apart = |(to, read): &(&str, &str)| count(to, name) + count(read, name) == 0;
            return (!names_own(body, name)
                && !names_own(body, value)
                && (behind.is_empty() || plain && behind.iter().all(apart))
                && later.iter().all(|other| {
                    count(other.value, name) == 0 && count(starts[start].value, other.name) == 0
                }))
            .then_some((start, at));
        }
        behind.push((name, value));
    }
    None
}

impl Place<'_> {
    /// What the statements `before` the loop of `item` give which variables,
    /// where they may run also without the loop.
    fn starts<'a>(&self, item: &Item, before: &'a [Item]) -> Option<Vec<Start<'a>>> {
        let mut starts: Vec<Start<'a>> = Vec::new();
        if before.is_empty() {
            return Some(starts);
        }
        let whole = printed(self.tree);
        let own = printed(std::slice::from_ref(item));
        let mut labels = Vec::new();
        names(std::slice::from_ref(item), &mut labels);
        if !labels.is_empty() {
            // A jump into the loop would find the starts made.
            return None;
        }
        names(self.tree, &mut labels);
        let list = super::tail_copies::list_at(self.tree, self.path);
        let jumped = !labels.is_empty() || list.iter().any(|item| matches!(item, Item::Case(_)));
        for statement in before {
            let (left, value) = given(statement)?;
            let Item::Line(text) = statement else {
                return None;
            };
            let (name, kind) = match left.rsplit_once([' ', '*']) {
                None => (left, self.kind(left)?),
                // `T v = e;`: no jump may come by it.
                Some((_, name)) => {
                    let (kind, names) = listed(text)?;
                    let made = (whole.iter())
                        .filter(|line| declared(line.trim_start()).iter().any(|it| it == name))
                        .count();
                    // Another variable of the name may stand where it goes.
                    if jumped || names != [name] || made != 1 || count(self.header, name) > 0 {
                        return None;
                    }
                    (name, kind.to_owned())
                }
            };
            let named = |lines: &[String]| -> usize {
                let only = |line: &&String| {
                    line.contains('=') || !declared(line.trim_start()).iter().any(|it| it == name)
                };
                lines
                    .iter()
                    .filter(only)
                    .map(|line| count(line, name))
                    .sum()
            };
            let taken = own.iter().any(|line| {
                (identifier_places(line, name, &code_ranges(line)).into_iter())
                    .any(|at| line[..at].ends_with('&') && !line[..at].ends_with("&&"))
            });
            if !is_type(&kind)
                || taken
                || named(&whole) != named(&own)
                || !self.own_values(value)
                || starts.iter().any(|start| start.name == name)
            {
                return None;
            }
            starts.push(Start { name, kind, value });
        }
        // In a loop around this one, a start that reads what an earlier round
        // left would find another value.
        let stale = (starts.iter().enumerate()).any(|(at, start)| {
            (starts[at..].iter()).any(|later| count(start.value, later.name) > 0)
        });
        // Another variable of the name, in the loop.
        let hidden = own.iter().skip(1 + before.len()).any(|line| {
            (declared(line.trim_start()).iter())
                .any(|made| starts.iter().any(|start| start.name == made))
        });
        (!stale && !hidden).then_some(starts)
    }

    /// Whether `value` reads variables of the function and its frame alone, or
    /// takes an address.
    fn own_values(&self, value: &str) -> bool {
        let mut rest = value.to_owned();
        for (at, _) in value.match_indices('(') {
            let end = value[at..].find(')').map_or(value.len(), |end| at + end);
            if is_type(value[at + 1..end].trim_end()) {
                rest.replace_range(at..end, &" ".repeat(end - at));
            }
        }
        let byte = |c: char| !(c.is_ascii_alphanumeric() || "_.&".contains(c));
        rest.split(byte)
            .filter(|word| !word.is_empty())
            .all(|word| {
                word.starts_with(|first: char| first == '&' || first.is_ascii_digit())
                    || word.starts_with("frame.")
                    || self.kind(word).is_some()
            })
    }

    /// The type the variable or parameter `name` is declared with. None for a
    /// global, which is memory that other functions see.
    fn kind(&self, name: &str) -> Option<String> {
        if !name.bytes().all(super::guesses::ident_byte) {
            return None;
        }
        if let Some(kind) = kind_of(self.tree, self.path, self.index, name, None) {
            let global = ["extern ", "static "]
                .iter()
                .any(|word| kind.starts_with(word));
            return (!global).then_some(kind);
        }
        let header = self.header;
        let open = header.find('(')?;
        let at = (identifier_places(header, name, &code_ranges(header)).into_iter())
            .find(|&at| at > open)?;
        let from = header[..at].rfind(['(', ','])? + 1;
        let kind = header[from..at].trim();
        (is_type(kind) && !kind.contains('&')).then(|| kind.to_owned())
    }
}

/// The names a guard and the test of its loop read.
struct Names<'a> {
    place: &'a Place<'a>,
    starts: &'a [Start<'a>],
}

/// Bytes and sign of an integer type.
fn integer(kind: &str) -> Option<(u32, bool)> {
    Some(match kind {
        "int8_t" => (1, true),
        "uint8_t" => (1, false),
        "int16_t" => (2, true),
        "uint16_t" => (2, false),
        "int32_t" => (4, true),
        "uint32_t" => (4, false),
        "int64_t" => (8, true),
        "uint64_t" => (8, false),
        _ => return None,
    })
}

/// A literal that is an `int`.
fn literal(text: &str) -> Option<u64> {
    let value = match text.strip_prefix("0x") {
        Some(digits) => u64::from_str_radix(digits, 16).ok()?,
        None => text.parse().ok()?,
    };
    (i32::try_from(value).is_ok() && !text.starts_with('+')).then_some(value)
}

/// The cast in front of an operand, and what it casts.
fn cast(text: &str) -> (Option<&str>, &str) {
    let found = text.strip_prefix('(').and_then(|rest| {
        let (kind, rest) = rest.split_once(')')?;
        (is_type(kind) && !rest.is_empty()).then_some((Some(kind), rest))
    });
    found.unwrap_or((None, text))
}

impl Names<'_> {
    /// Whether the comparison `test` comes to what `guard` came to, with the
    /// variables the loop starts with.
    fn equal(&self, guard: &str, test: &str) -> bool {
        let (Some(was), Some(now)) = (compared(guard), compared(test)) else {
            return false;
        };
        let turned = match was.1 {
            "<" => ">",
            ">" => "<",
            "<=" => ">=",
            ">=" => "<=",
            sign => sign,
        };
        [was, (was.2, turned, was.0)].into_iter().any(|was| {
            was.1 == now.1
                && self.same(was.0, now.0, (now.1, was.2, now.2))
                && self.same(was.2, now.2, (now.1, was.0, now.0))
        })
    }

    /// Whether the operand `now` of the loop's test is the operand `was` of
    /// the guard when the loop starts. `beside` has the sign and the other
    /// operand of each.
    fn same(&self, was: &str, now: &str, beside: (&str, &str, &str)) -> bool {
        let named = |start: &&Start<'_>| count(now, start.name) > 0;
        if !self.starts.iter().any(|start| named(&start)) {
            return was == now;
        }
        let (to, name) = cast(now);
        let Some(start) = self.starts.iter().find(|start| start.name == name) else {
            return false;
        };
        let kind = to.unwrap_or(&start.kind);
        let equality = ["==", "!="].contains(&beside.0);
        if let "float" | "double" = kind {
            let real = was.contains('.') && was.ends_with('f') == (kind == "float");
            return to.is_none() && real && was == start.value;
        }
        if let Some(value) = literal(start.value) {
            let (Some(held), Some((size, signed))) = (integer(&start.kind), integer(kind)) else {
                return false;
            };
            let fits =
                |(size, signed): (u32, bool)| value < 1 << (size * 8 - u32::from(signed)).min(63);
            return literal(was) == Some(value)
                && fits(held)
                && fits((size, signed))
                // An operand of `int`, as the literal is one.
                && (size < 4
                    || (size, signed) == (4, true)
                    || (self.integer(beside.2)).is_some_and(|(other, of_sign)| {
                        equality || !of_sign || signed || size < other
                    }));
        }
        // Another variable, that no start changes.
        let (from, source) = cast(was);
        if source != start.value || self.starts.iter().any(|start| start.name == source) {
            return false;
        }
        let Some(source) = self.place.kind(source) else {
            return false;
        };
        if equality && beside.1 == "0" && beside.2 == "0" && from.is_none() && to.is_none() {
            let wide = integer(&start.kind).is_some_and(|(size, _)| size == 8);
            if start.kind.ends_with('*') && source.ends_with('*')
                || wide && integer(&source).is_some()
            {
                return true;
            }
        }
        let same = from.unwrap_or(&source) == kind;
        same && match (integer(&start.kind), integer(kind)) {
            (Some((held, _)), Some((read, _))) => held >= read,
            _ => start.kind == source && from.is_none() && to.is_none(),
        }
    }

    /// The integer type the operand `text` says it has.
    fn integer(&self, text: &str) -> Option<(u32, bool)> {
        if !one(text) {
            return None;
        }
        if literal(text).is_some() {
            return Some((4, true));
        }
        let loaded = (text.strip_prefix("*(")).and_then(|rest| rest.split_once("*)"));
        if let Some((kind, _)) = loaded {
            return integer(kind.trim_end());
        }
        match cast(text) {
            (Some(kind), _) => integer(kind),
            (None, name) => integer(&self.place.kind(name)?),
        }
    }
}

#[cfg(test)]
#[path = "loop_guards_tests.rs"]
mod tests;
