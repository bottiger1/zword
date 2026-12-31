//! Variables a jump comes past.
//!
//! ```c
//! if (n == 0) goto done;
//! uint32_t v3 = f(n);
//! ...
//! done:
//! ```
//!
//! C++ has no jump into the scope of a variable with an initialiser, and a
//! `case` label behind one in its `switch` is such a jump. The variable is
//! declared without a value before the first of these jumps, in the block that
//! holds them all, and its line gives it the value (the readable view; the
//! printer declares it at the top of the function, [`names`]):
//!
//! ```c
//! uint32_t v3;
//! if (n == 0) goto done;
//! v3 = f(n);
//! ```
//!
//! Nothing else moves. A jump out of a block or past the whole of it comes
//! past none of its variables, and neither does a jump back to a label before
//! the declaration. Where the name is another variable's in the block the
//! declaration would go to, it stands right before its line instead: no rule
//! is against a jump past a number or a pointer without an initialiser.
//!
//! Left as they are: references, `const` and `auto` variables, arrays,
//! structures, values in braces, and the counter a `for` declares.

use std::collections::BTreeMap;
use std::ops::Range;

use super::scan::Scan;
use super::stack_arrays::{matching, word, words};

/// Variables moved in one function.
const MOST: usize = 4096;

/// A jump: its line, or that of the `switch`, and the line of the label.
struct Jump {
    from: usize,
    to: usize,
}

/// `uint32_t v3 = f(n);`
struct Declared {
    line: usize,
    /// `uint32_t `, `struct T *`, with the comments in it.
    ty: Range<usize>,
    name: Range<usize>,
    /// `)(int)` of a pointer to a function.
    rest: Range<usize>,
}

/// The body and its blocks. A block goes by the line that opens it.
struct Body {
    /// Each line without comments and what literals spell, up to its `//`.
    code: Vec<String>,
    /// The block each line is in.
    inside: Vec<Option<usize>>,
    /// The line of the `}` of each block, and the block of each such line.
    close: BTreeMap<usize, usize>,
    opened: BTreeMap<usize, usize>,
    /// The line of the last `}`.
    end: usize,
}

/// Where a variable is known: the block, by the line that opens it, and the
/// first line in it that may name the variable.
#[derive(Clone, Copy)]
struct Scope {
    block: Option<usize>,
    from: usize,
}

/// Declares the variables jumps come past before the first of the jumps.
pub(super) fn apply(lines: &mut Vec<String>) {
    let jumps = |line: &String| line.contains("goto ") || line.trim_start().starts_with("case ");
    let Some(header) = super::guesses::declaration(lines) else {
        return;
    };
    if !lines[header..].iter().any(jumps) {
        return;
    }
    let mut above: BTreeMap<usize, Vec<Declared>> = BTreeMap::new();
    {
        let range = super::stack_objects::routine(lines, header);
        let Some(body) = Body::of(lines, range.clone()) else {
            return;
        };
        let Some(jumps) = jumps_of(&body, range.clone()) else {
            return;
        };
        let mut named: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (_, name) in words(&lines[header]) {
            named.entry(name).or_default().push(header);
        }
        for at in range.clone() {
            for (_, name) in variables(&body.code[at]) {
                named.entry(name).or_default().push(at);
            }
        }
        let mut left = MOST;
        for line in range {
            let Some((found, own)) = come_past(&lines[line], &body, &jumps, line) else {
                continue;
            };
            if left == 0 {
                return;
            }
            left -= 1;
            let name = &body.code[line][found.name.clone()];
            // Anywhere in the block, or as a parameter if it is the outermost.
            let other = |block: Option<usize>| {
                let whole = block.unwrap_or(header)..body.end_of(block);
                let known = line..body.end_of(own.block);
                (named.get(name).into_iter().flatten())
                    .any(|at| whole.contains(at) && !known.contains(at))
            };
            let at = match body.before(line, own, &jumps) {
                // The comments above the statement stay with it.
                Some(scope) if !other(scope.block) => (header + 1..=scope.from)
                    .rev()
                    .find(|&at| !lines[at - 1].trim_start().starts_with("//"))
                    .unwrap_or(scope.from),
                Some(_) => line,
                None => continue,
            };
            above.entry(at).or_default().push(found);
        }
    }
    if above.is_empty() {
        return;
    }
    let mut new = Vec::with_capacity(lines.len() + above.len());
    let mut assigned = lines.clone();
    for found in above.values().flatten() {
        let line = &lines[found.line];
        let value = &line[found.rest.end..];
        let indent = &line[..found.ty.start];
        assigned[found.line] = format!("{indent}{}{value}", &line[found.name.clone()]);
    }
    for (at, line) in assigned.into_iter().enumerate() {
        if let Some(all) = above.get(&at) {
            let indent = &line[..line.len() - line.trim_start().len()];
            for text in declarations(lines, all) {
                new.push(format!("{indent}{text}"));
            }
        }
        new.push(line);
    }
    *lines = new;
}

/// The names of the variables jumps come past in `lines`, the lines between
/// the braces of a function. The printer declares these at its top.
pub(super) fn names<T: AsRef<str>>(lines: &[T]) -> Vec<String> {
    let jumps = |line: &T| line.as_ref().contains("goto ") || line.as_ref().contains("case ");
    if !lines.iter().any(jumps) {
        return Vec::new();
    }
    let body = Body::of(lines, 0..lines.len());
    let Some((body, jumps)) = body.and_then(|body| {
        let jumps = jumps_of(&body, 0..lines.len())?;
        Some((body, jumps))
    }) else {
        return Vec::new();
    };
    (0..lines.len())
        .filter_map(|line| come_past(lines[line].as_ref(), &body, &jumps, line))
        .map(|(found, _)| body.code[found.line][found.name].to_owned())
        .collect()
}

/// The variable `line` declares and its scope, if a jump comes past it.
fn come_past(text: &str, body: &Body, jumps: &[Jump], line: usize) -> Option<(Declared, Scope)> {
    let own = Scope {
        block: body.inside[line],
        from: line + 1,
    };
    let past = |jump| body.past(own, jump);
    let found = declared(text, &body.code[line], line)?;
    jumps.iter().any(past).then_some((found, own))
}

/// `uint32_t v3, v5;`: one line for each type, in the order they come.
fn declarations(lines: &[String], all: &[Declared]) -> Vec<String> {
    let mut texts: Vec<(&str, String)> = Vec::new();
    for found in all {
        let line = &lines[found.line];
        let ty = &line[found.ty.clone()];
        let name = &line[found.name.clone()];
        let alone = ty.contains("/*") || !found.rest.is_empty();
        let base = ty.trim_end_matches(['*', ' ']);
        let known = texts.iter_mut().find(|(known, _)| *known == ty && !alone);
        match known {
            Some((_, text)) => {
                text.push_str(", ");
                text.push_str(ty[base.len()..].trim_start());
                text.push_str(name);
            }
            None => {
                let key = if alone { "" } else { ty };
                texts.push((key, format!("{ty}{name}{}", &line[found.rest.clone()])));
            }
        }
    }
    texts.into_iter().map(|(_, text)| text + ";").collect()
}

impl Body {
    /// `None` where the brackets of the lines `range` do not match.
    fn of<T: AsRef<str>>(lines: &[T], range: Range<usize>) -> Option<Self> {
        let mut body = Self {
            code: vec![String::new(); lines.len()],
            inside: vec![None; lines.len()],
            close: BTreeMap::new(),
            opened: BTreeMap::new(),
            end: range.end,
        };
        let mut open = Vec::new();
        for at in range {
            let mut code = Scan::of(lines[at].as_ref()).code();
            code.truncate(code.find("//").unwrap_or(code.len()));
            let text = code.trim();
            if text.starts_with('}') {
                let block = open.pop()?;
                body.close.insert(block, at);
                body.opened.insert(at, block);
            }
            body.inside[at] = open.last().copied();
            if text.ends_with('{') {
                open.push(at);
            }
            body.code[at] = code;
        }
        open.is_empty().then_some(body)
    }

    /// The line that closes `block`.
    fn end_of(&self, block: Option<usize>) -> usize {
        block
            .and_then(|open| self.close.get(&open).copied())
            .unwrap_or(self.end)
    }

    /// Whether `jump` goes into `scope` from outside.
    fn past(&self, scope: Scope, jump: &Jump) -> bool {
        let known = scope.from..self.end_of(scope.block);
        known.contains(&jump.to) && !known.contains(&jump.from)
    }

    /// The scope of a variable that `line` declares in `own` if it is declared
    /// before all jumps into that scope, and before those into the one it then
    /// has.
    fn before(&self, line: usize, own: Scope, jumps: &[Jump]) -> Option<Scope> {
        let mut scope = own;
        let mut block = own.block;
        let mut first = line;
        loop {
            let from: Vec<usize> = (jumps.iter())
                .filter(|jump| self.past(scope, jump))
                .map(|jump| jump.from)
                .collect();
            if from.is_empty() {
                break;
            }
            for &from in &from {
                while let Some(open) = block
                    && !(open + 1..self.end_of(block)).contains(&from)
                {
                    block = self.inside[open];
                }
            }
            first = self.statement(first, block)?;
            for from in from {
                first = first.min(self.statement(from, block)?);
            }
            scope = Scope { block, from: first };
        }
        // Between two statements: a line that goes on with the one above it is
        // none.
        let before = (0..first)
            .rev()
            .map(|at| self.code[at].trim())
            .find(|code| !code.is_empty());
        let goes_on = words(&self.code[first])
            .next()
            .is_some_and(|(_, word)| matches!(word, "else" | "catch"));
        (!goes_on && before.is_none_or(|code| code.ends_with([';', '{', '}', ':'])))
            .then_some(scope)
    }

    /// The line the statement of `block` starts with that `line` is in.
    fn statement(&self, line: usize, block: Option<usize>) -> Option<usize> {
        let mut at = line;
        while self.inside[at] != block {
            at = self.inside[at]?;
        }
        while self.code[at].trim_start().starts_with('}') {
            at = *self.opened.get(&at)?;
        }
        Some(at)
    }
}

/// The names in `code` that may be variables: no members.
fn variables(code: &str) -> impl Iterator<Item = (usize, &str)> {
    words(code).filter(|&(at, _)| !code[..at].ends_with('.') && !code[..at].ends_with("->"))
}

/// The jumps between the lines of `range`, `None` where a label is there
/// twice or one goes to an address.
fn jumps_of(body: &Body, range: Range<usize>) -> Option<Vec<Jump>> {
    let mut labels = BTreeMap::new();
    let mut gotos = Vec::new();
    let mut jumps = Vec::new();
    for at in range {
        let code = body.code[at].trim();
        let (first, name) = words(code).next().unwrap_or((0, ""));
        let behind = &code[first + name.len()..];
        if name == "case" || name == "default" && behind.trim_start().starts_with(':') {
            jumps.push(Jump {
                from: body.inside[at]?,
                to: at,
            });
        } else if first == 0
            && !name.is_empty()
            && behind.starts_with(':')
            && !behind.starts_with("::")
            && labels.insert(name, at).is_some()
        {
            return None;
        }
        for (word, _) in words(code).filter(|&(_, name)| name == "goto") {
            let to = code[word + "goto".len()..].trim_start();
            let length = to.bytes().take_while(|&byte| self::word(byte)).count();
            if length == 0 {
                return None;
            }
            gotos.push((at, &to[..length]));
        }
    }
    // A label behind the body is in the scope of none of its variables.
    jumps.extend(gotos.into_iter().filter_map(|(from, label)| {
        let &to = labels.get(label)?;
        Some(Jump { from, to })
    }));
    Some(jumps)
}

/// The variable `text`, the line at `line`, declares with a value that an
/// assignment can give it.
fn declared(text: &str, code: &str, line: usize) -> Option<Declared> {
    let start = text.len() - text.trim_start().len();
    let (left, value) = code.split_once(" = ")?;
    let value = value.trim().strip_suffix(';')?;
    if value.contains(';') || value.starts_with('{') || lists(value) {
        return None;
    }
    let left = left.trim_end();
    if left.ends_with(')') {
        // `int (__cdecl *v13)(void *, int)`
        let open = start + left.get(start..)?.find('(')?;
        let close = matching(left, open)?;
        let inner = &left[open + 1..close];
        let star = inner.rfind('*')?;
        let convention = inner[..star].trim();
        let name = open + 1 + star + 1..close;
        let list =
            left[close + 1..].starts_with('(') && matching(left, close + 1) == Some(left.len() - 1);
        return (list
            && convention.bytes().all(word)
            && is_name(&left[name.clone()])
            && left[start..open].ends_with([' ', '*'])
            && plain(left[start..open].trim()))
        .then_some(Declared {
            line,
            ty: start..name.start,
            name,
            rest: close..left.len(),
        });
    }
    let length = left.bytes().rev().take_while(|&byte| word(byte)).count();
    let name = left.len() - length..left.len();
    let ty = left.get(start..name.start)?;
    (is_name(&left[name.clone()]) && ty.ends_with([' ', '*']) && plain(ty.trim())).then_some(
        Declared {
            line,
            ty: start..name.start,
            name,
            rest: left.len()..left.len(),
        },
    )
}

/// Whether `text` can be a variable's name.
fn is_name(text: &str) -> bool {
    !text.is_empty() && !text.starts_with(|c: char| c.is_ascii_digit())
}

/// Whether `value` has a comma that stands in no bracket: `1, b = 2`.
fn lists(value: &str) -> bool {
    let mut depth = 0usize;
    let mut angles = 0usize;
    let (mut before, mut last) = (b' ', b' ');
    for byte in value.bytes() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            // `f<int, 2>(x)`, `operator+<int, 2>(x)`: an operator between two
            // values has a space before it.
            b'<' if !matches!(last, b' ' | b'<') => angles += 1,
            b'>' if angles > 0 && last != b'-' && (last != b' ' || before == b'>') => angles -= 1,
            b',' if depth == 0 && angles == 0 => return true,
            _ => {}
        }
        (before, last) = (last, byte);
    }
    false
}

/// Whether a variable of type `ty` may be declared without a value and given
/// one later: a pointer, or a type spelled as no structure. A type name alone
/// is taken for a number's, as the printer writes `struct` before a class.
fn plain(ty: &str) -> bool {
    // First words of other statements, and of declarations that mean more.
    const STATEMENTS: [&str; 15] = [
        "return",
        "goto",
        "else",
        "case",
        "default",
        "do",
        "throw",
        "delete",
        "new",
        "typedef",
        "using",
        "static",
        "extern",
        "register",
        "constexpr",
    ];
    const KEPT: [&str; 6] = ["auto", "const", "volatile", "struct", "class", "union"];
    if !ty.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return false;
    }
    let mut names = words(ty).map(|(_, name)| name);
    if names
        .next()
        .is_some_and(|first| STATEMENTS.contains(&first))
    {
        return false;
    }
    if ty.ends_with('*') {
        return !ty.starts_with("auto ")
            && !ty.contains(['=', '&', '(', ')', '[', ';', '"', '?', '+', '-', '/', '|'])
            && !ty.contains("*const")
            && !ty.contains("* const");
    }
    let path = ty.starts_with("enum ");
    ty.bytes()
        .all(|byte| word(byte) || byte == b' ' || path && byte == b':')
        && !words(ty).any(|(_, name)| KEPT.contains(&name))
}

#[cfg(test)]
#[path = "crossed_tests.rs"]
mod tests;
