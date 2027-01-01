//! Short ends written again in the place of a jump to them (the
//! `--readable` view, [`super::guesses`]).
//!
//! The layout prints a tail of a few lines once and jumps to it from the
//! other places that run it:
//!
//! ```c
//! if (a) { A; if (b) goto L; B; } else { C; L: T } R
//! ```
//!
//! C code has such a tail twice more often than it has the `goto`:
//!
//! ```c
//! if (a) { A; if (b) { T } else { B; } } else { C; T } R
//! ```
//!
//! [`apply`] writes the tail in the place of each jump, where the text then
//! needs no jump at all; a text that keeps one stays as it was. No statement
//! changes, and every path runs the lines it ran in the same order, a call or
//! a store of the tail once as before. So this is no guess and has no mark.
//!
//! The lines are read as a tree of blocks. A line that is none of the forms
//! known here, a label nothing names (an indirect jump may go there) or a tree
//! that does not print as the same lines leaves the text alone. A tail is
//! written again only
//!
//! * up to the end of the function, or to the end of its arm where the place of
//!   the jump runs on to the same line, or to a `break` or `continue` of the
//!   same loop or `switch`;
//! * of at most [`MAX_TAIL`] lines, none of them a loop, a `switch`, a jump, a
//!   label or a line of its own for a remark;
//! * where each name in it is the same variable at both places, and each call
//!   stands in the same marked regions ([`super::region_marks`]).

use std::collections::HashMap;

use super::equal_ends::Shared;
use super::guesses::{closing, code_ranges, declaration, ident_byte, in_code};
use super::region_marks;
use super::unread_text::parameter_names;

/// Lines of a tail written again.
const MAX_TAIL: usize = 6;
/// Lines a function may grow by, or a quarter of its own if that is more.
const MAX_GROWTH: usize = 20;
/// Jumps of a function that is looked at, and its lines.
const MAX_JUMPS: usize = 64;
pub(super) const MAX_LINES: usize = 4_000;
/// Lines looked at for all jumps, each of which may look at every other.
const MAX_WORK: usize = 1_500_000;
const MAX_DEPTH: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Item {
    Line(String),
    Label(String),
    /// `case 1: case 2:` or `default:`.
    Case(String),
    If {
        /// `if (c)`.
        head: String,
        then_: Vec<Item>,
        else_: Option<Vec<Item>>,
        /// Printed `if (c) statement;`.
        short: bool,
        /// Printed behind its `else`.
        chained: bool,
    },
    Block {
        kind: Kind,
        head: String,
        body: Vec<Item>,
        close: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Loop,
    /// `do { } while (0);`
    Once,
    Switch,
    /// `struct { ... } name;`
    Type,
}

/// The index of each enclosing item, and which of its lists (1: `else`).
pub(super) type Path = Vec<(usize, usize)>;

/// Where control is: before an item of a list, or at the end of a loop's body
/// or of the function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Point {
    Before(Path, usize),
    EndOfBody(Path),
    End,
}

/// Write short tails in the place of the jumps to them, where that leaves the
/// whole function `lines` without a jump.
pub(super) fn apply(lines: &mut Vec<String>) {
    if lines.len() > MAX_LINES || !lines.iter().any(|line| line.contains("goto ")) {
        return;
    }
    in_front_of_pads(lines, rewritten);
}

/// Put what `rewrite` makes of the header and body of the function `lines` in
/// place of the body, where the landing pads behind it allow it
/// ([`Shared`]).
pub(super) fn in_front_of_pads(
    lines: &mut Vec<String>,
    rewrite: impl Fn(&str, &[String], &Shared) -> Option<Vec<String>>,
) {
    let Some(at) = declaration(lines) else {
        return;
    };
    let Some(end) = lines[at..].iter().position(|line| line == "}") else {
        return;
    };
    let behind = lines.split_off(at + end + 1);
    let header = &lines[at];
    let old = &lines[at + 1..];
    let shared = if behind.is_empty() {
        Some(Shared::default())
    } else {
        tree_of(header, old).and_then(|tree| Shared::of(&tree, &parameter_names(header), &behind))
    };
    let body = shared.and_then(|shared| {
        rewrite(header, old, &shared).filter(|new| behind.is_empty() || shared.kept(old, new))
    });
    if let Some(body) = body {
        lines.truncate(at + 1);
        lines.extend(body);
    }
    lines.extend(behind);
}

/// Leave out each `goto L;` behind which control runs on to `L:` anyway, over
/// other labels, `case 1:` and the ends of blocks, and each label nothing jumps
/// to then. A jump that is all an `if` has stays.
pub(super) fn drop_jumps_to_next(lines: &mut Vec<String>) {
    if lines.len() > MAX_LINES || !lines.iter().any(|line| line.contains("goto ")) {
        return;
    }
    in_front_of_pads(lines, without_jumps_to_next);
}

fn without_jumps_to_next(header: &str, lines: &[String], _: &Shared) -> Option<Vec<String>> {
    let mut tree = tree_of(header, lines)?;
    let mut labels = Vec::new();
    names(&tree, &mut labels);
    let mut once = labels.clone();
    once.sort_unstable();
    once.dedup();
    if once.len() != labels.len() {
        return None;
    }
    let mut sites = Vec::new();
    find_jumps(&tree, &mut Vec::new(), &mut sites);
    let mut dropped = Vec::new();
    // From the last, so that the places of the others stay.
    for (path, index, label) in sites.iter().rev() {
        let alone = path.last().is_some_and(|&(parent, _)| {
            matches!(
                list_at(&tree, &path[..path.len() - 1])[parent],
                Item::If { .. }
            ) && list_at(&tree, path).iter().all(|item| {
                remark(item) || matches!(item, Item::Line(text) if jump(text).is_some())
            })
        });
        if alone {
            continue;
        }
        let Some((home, at)) = find_label(&tree, &mut Vec::new(), label) else {
            continue;
        };
        if point(&tree, path, index + 1) == point(&tree, &home, at) {
            list_at_mut(&mut tree, path)?.remove(*index);
            dropped.push(label);
        }
    }
    if dropped.is_empty() {
        return None;
    }
    let mut jumps = HashMap::new();
    count_jumps(&tree, &mut jumps);
    for label in dropped {
        if !jumps.contains_key(label)
            && let Some((home, at)) = find_label(&tree, &mut Vec::new(), label)
        {
            list_at_mut(&mut tree, &home)?.remove(at);
        }
    }
    let mut out = printed(&tree);
    out.push("}".to_owned());
    Some(out)
}

/// The body `lines` of a function as a tree that prints as the same lines.
pub(super) fn tree_of(header: &str, lines: &[String]) -> Option<Vec<Item>> {
    if !header.ends_with('{') || lines.last()? != "}" {
        return None;
    }
    let mut rest = lines;
    let tree = parse(&mut rest, 0)?;
    (rest.len() == 1 && printed(&tree) == lines[..lines.len() - 1]).then_some(tree)
}

fn rewritten(header: &str, lines: &[String], _: &Shared) -> Option<Vec<String>> {
    let mut lines = lines.to_vec();
    if !region_marks::mark(&mut lines) {
        return None;
    }
    let mut tree = tree_of(header, &lines)?;
    let mut jumps = HashMap::new();
    count_jumps(&tree, &mut jumps);
    let mut labels = Vec::new();
    names(&tree, &mut labels);
    let total: usize = jumps.values().sum();
    if total == 0
        || total > MAX_JUMPS
        || total * total * lines.len() > MAX_WORK
        || labels.len() != jumps.len()
        || !labels.iter().all(|label| jumps.contains_key(label))
    {
        return None;
    }
    let joined = super::jump_tests::joined(&mut tree);
    let done = |tree: &[Item]| {
        let mut out = printed(tree);
        out.push("}".to_owned());
        out.iter_mut().for_each(region_marks::unmark);
        out
    };
    let copied = copied(&tree, gives_nothing(header));
    copied.or(joined.then_some(tree)).map(|tree| done(&tree))
}

/// The tree with a tail in the place of each jump, where that can be all.
fn copied(tree: &[Item], void: bool) -> Option<Vec<Item>> {
    let mut jumps = HashMap::new();
    count_jumps(tree, &mut jumps);
    let lines = printed(tree).len() + 1;
    let most = lines + MAX_GROWTH.max(lines / 4);
    let mut tree = tree.to_vec();
    // Each round takes one jump out and writes none.
    for _ in 0..jumps.values().sum() {
        let mut sites = Vec::new();
        find_jumps(&tree, &mut Vec::new(), &mut sites);
        tree = sites.iter().find_map(|(path, index, label)| {
            replaced(&tree, path, *index, label, void).filter(|next| region_marks::held(next))
        })?;
        if printed(&tree).len() + 1 > most {
            return None;
        }
        if !jumps_in(&tree) {
            break;
        }
    }
    Some(tree)
}

/// Whether a function declared as `header` gives nothing: `void f(..)`, not
/// `void *f(..)` or `void (*f(..))(..)`.
pub(super) fn gives_nothing(header: &str) -> bool {
    // (`void /*~*/ f(..)`)
    let header = code(header);
    (header.strip_prefix("void ")).is_some_and(|rest| {
        rest.trim_start()
            .starts_with(|c: char| c.is_ascii() && ident_byte(c as u8))
    })
}

/// The label a statement jumps to.
pub(super) fn jump(text: &str) -> Option<&str> {
    let (label, rest) = text.strip_prefix("goto ")?.split_once(';')?;
    (label.bytes().all(ident_byte) && blank(rest)).then_some(label)
}

/// Whether nothing but remarks stands in `text`.
fn blank(text: &str) -> bool {
    code_ranges(text)
        .into_iter()
        .all(|range| text[range].trim().is_empty())
}

pub(super) fn word(text: &str, word: &str) -> bool {
    text.strip_prefix(word)
        .is_some_and(|rest| !rest.bytes().next().is_some_and(ident_byte))
}

/// The items up to the line that closes their list.
fn parse(lines: &mut &[String], depth: usize) -> Option<Vec<Item>> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut out = Vec::new();
    loop {
        let line = lines.first()?.trim_start();
        if line.starts_with('}') {
            return Some(out);
        }
        *lines = &lines[1..];
        out.push(item(line, lines, depth)?);
    }
}

fn item(line: &str, lines: &mut &[String], depth: usize) -> Option<Item> {
    if let Some(label) = line.strip_suffix(':')
        && !label.is_empty()
        && label.bytes().all(ident_byte)
        && label != "default"
    {
        return Some(Item::Label(label.to_owned()));
    }
    if (word(line, "case") || word(line, "default")) && line.ends_with(':') {
        return Some(Item::Case(line.to_owned()));
    }
    if let Some(head) = line.strip_suffix(" {") {
        return opened(head, lines, depth, false);
    }
    if word(line, "if") {
        let ranges = code_ranges(line);
        let open = line.find('(')?;
        let close = closing(line, open, &ranges)?;
        let statement = line[close + 1..].strip_prefix(' ')?;
        // (Not `if (a) if (b) x;`. Of `if (a) x; y;` only `x;` is the arm:
        // the tree does not print that line, and so the text has no tree.)
        let inner = [simple(statement)?].to_vec();
        return Some(Item::If {
            head: line[..=close].to_owned(),
            then_: inner,
            else_: None,
            short: true,
            chained: false,
        });
    }
    simple(line)
}

/// The statements that stand on the line `text`, without a loop or a `switch`.
fn statements(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut depth = 0_usize;
    for range in code_ranges(text) {
        for part in text[range].chars() {
            match part {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.saturating_sub(1),
                ';' if depth == 0 => {
                    out.push(String::new());
                    continue;
                }
                _ => {}
            }
            if let Some(last) = out.last_mut() {
                last.push(part);
            }
        }
    }
    // (What a statement ends with is behind the last `;`.)
    let end = out.pop().unwrap_or_default();
    if !end.trim().is_empty() {
        out.push(end);
    }
    for statement in &mut out {
        *statement = statement.trim().to_owned();
    }
    out
}

/// Whether `text` can be the arm of an `if` without braces. A call of a
/// function without a result that ends its caller is one line and two
/// statements, `f(x); return;`.
pub(super) fn one_statement(text: &str) -> bool {
    !text.starts_with("//") && statements(text).len() == 1
}

/// Whether `text`, a line with several statements, is a row of plain ones: one
/// that ends in no jump but a `return`, and has no `else` or label.
fn row(text: &str) -> bool {
    const LAST: [&str; 4] = ["return", "break", "continue", "goto"];
    let all = statements(text);
    let Some((last, first)) = all.split_last() else {
        return true;
    };
    let labelled = |text: &str| {
        let name = text.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
        name.len() < text.len() && name.starts_with(':') && !name.starts_with("::")
    };
    !all.iter().any(|text| labelled(text) || word(text, "else"))
        && (first.is_empty() || !LAST[1..].iter().any(|jump| word(last, jump)))
        && !(first.iter()).any(|text| LAST.iter().any(|jump| word(text, jump)))
}

/// A line of statements without a block, or a remark.
fn simple(line: &str) -> Option<Item> {
    const OTHERS: [&str; 11] = [
        "if", "else", "while", "for", "do", "switch", "case", "default", "asm", "__try", "__except",
    ];
    if line.starts_with("//") {
        return Some(Item::Line(line.to_owned()));
    }
    let ranges = code_ranges(line);
    let last = (ranges.iter().rev())
        .map(|range| line[range.clone()].trim_end())
        .find(|code| !code.is_empty())?;
    if !last.ends_with(';')
        || OTHERS.iter().any(|other| word(line, other))
        || line.contains("__jump_indirect")
        || line.contains("&&L_")
        || !row(line)
        // `goto` in another form than `goto L;`.
        || jump(line).is_none()
            && (line.match_indices("goto ")).any(|(at, _)| in_code(&ranges, at))
    {
        return None;
    }
    Some(Item::Line(line.to_owned()))
}

/// The block `head {` opens. Its last line is taken from `lines`.
fn opened(head: &str, lines: &mut &[String], depth: usize, chained: bool) -> Option<Item> {
    let body = parse(lines, depth + 1)?;
    let close = lines.first()?.trim_start();
    if word(head, "if") {
        let else_ = if close == "}" {
            *lines = &lines[1..];
            None
        } else if close == "} else {" {
            *lines = &lines[1..];
            let arm = parse(lines, depth + 1)?;
            if lines.first()?.trim_start() != "}" {
                return None;
            }
            *lines = &lines[1..];
            Some(arm)
        } else {
            let head = close.strip_prefix("} else ")?.strip_suffix(" {")?;
            if !word(head, "if") {
                return None;
            }
            *lines = &lines[1..];
            Some(vec![opened(head, lines, depth + 1, true)?])
        };
        return Some(Item::If {
            head: head.to_owned(),
            then_: body,
            else_,
            short: false,
            chained,
        });
    }
    let kind = if head == "do" {
        if !close.starts_with("} while (") || !close.ends_with(");") {
            return None;
        }
        match close {
            "} while (0);" => Kind::Once,
            _ => Kind::Loop,
        }
    } else if word(head, "while") || word(head, "for") {
        Kind::Loop
    } else if word(head, "switch") {
        Kind::Switch
    } else if ["struct", "union"].contains(&head) {
        Kind::Type
    } else {
        return None;
    };
    if matches!(kind, Kind::Switch) && !matches!(body.first(), None | Some(Item::Case(_)))
        || matches!(kind, Kind::Type) && !body.iter().all(|item| matches!(item, Item::Line(_)))
        || head != "do" && kind != Kind::Type && close != "}"
        || kind == Kind::Type && !close.ends_with(';')
    {
        return None;
    }
    *lines = &lines[1..];
    Some(Item::Block {
        kind,
        head: head.to_owned(),
        body,
        close: close.to_owned(),
    })
}

pub(super) fn printed(tree: &[Item]) -> Vec<String> {
    let mut out = Vec::new();
    print(tree, 1, &mut out);
    out
}

fn put(out: &mut Vec<String>, depth: usize, text: &str) {
    out.push(format!("{}{text}", "    ".repeat(depth)));
}

fn print(list: &[Item], depth: usize, out: &mut Vec<String>) {
    for item in list {
        match item {
            Item::Line(text) => put(out, depth, text),
            Item::Label(label) => put(out, depth - 1, &format!("{label}:")),
            Item::Case(text) => put(out, depth - 1, text),
            Item::If { .. } => print_if(item, depth, "", out),
            Item::Block {
                head, body, close, ..
            } => {
                put(out, depth, &format!("{head} {{"));
                print(body, depth + 1, out);
                put(out, depth, close);
            }
        }
    }
}

/// An `if` behind `before`: nothing, or the `} else ` of the one it is
/// chained to.
fn print_if(item: &Item, depth: usize, before: &str, out: &mut Vec<String>) {
    let Item::If {
        head,
        then_,
        else_,
        short,
        ..
    } = item
    else {
        return;
    };
    if let ([Item::Line(text)], None, true, "") = (then_.as_slice(), else_, *short, before)
        && one_statement(text)
    {
        return put(out, depth, &format!("{head} {text}"));
    }
    put(out, depth, &format!("{before}{head} {{"));
    print(then_, depth + 1, out);
    match else_.as_deref() {
        Some([inner @ Item::If { chained: true, .. }]) => {
            return print_if(inner, depth, "} else ", out);
        }
        Some(list) => {
            put(out, depth, "} else {");
            print(list, depth + 1, out);
        }
        None => {}
    }
    put(out, depth, "}");
}

/// The lists of an item, by their slots.
pub(super) fn lists(item: &Item) -> Vec<&Vec<Item>> {
    match item {
        Item::If { then_, else_, .. } => [Some(then_), else_.as_ref()]
            .into_iter()
            .flatten()
            .collect(),
        Item::Block { body, .. } => vec![body],
        _ => Vec::new(),
    }
}

pub(super) fn list_at<'a>(tree: &'a Vec<Item>, path: &[(usize, usize)]) -> &'a Vec<Item> {
    (path.iter()).fold(tree, |list, &(index, slot)| lists(&list[index])[slot])
}

pub(super) fn list_at_mut<'a>(
    tree: &'a mut Vec<Item>,
    path: &[(usize, usize)],
) -> Option<&'a mut Vec<Item>> {
    let Some((&(index, slot), rest)) = path.split_first() else {
        return Some(tree);
    };
    let inner = match (tree.get_mut(index)?, slot) {
        (Item::If { then_, .. }, 0) => then_,
        (Item::If { else_, .. }, _) => else_.as_mut()?,
        (Item::Block { body, .. }, _) => body,
        _ => return None,
    };
    list_at_mut(inner, rest)
}

pub(super) fn count_jumps(list: &[Item], count: &mut HashMap<String, usize>) {
    for item in list {
        if let Item::Line(text) = item
            && let Some(label) = jump(text)
        {
            *count.entry(label.to_owned()).or_default() += 1;
        }
        for inner in lists(item) {
            count_jumps(inner, count);
        }
    }
}

/// Whether `list` has at least `count` jumps to `label`.
pub(super) fn jumps_to(list: &[Item], label: &str, count: usize) -> bool {
    let mut jumps = HashMap::new();
    count_jumps(list, &mut jumps);
    jumps.get(label).is_some_and(|&jumps| jumps >= count)
}

fn jumps_in(list: &[Item]) -> bool {
    let mut count = HashMap::new();
    count_jumps(list, &mut count);
    !count.is_empty()
}

pub(super) fn names(list: &[Item], labels: &mut Vec<String>) {
    for item in list {
        if let Item::Label(label) = item {
            labels.push(label.clone());
        }
        for inner in lists(item) {
            names(inner, labels);
        }
    }
}

pub(super) fn find_jumps(list: &[Item], path: &mut Path, found: &mut Vec<(Path, usize, String)>) {
    for (index, item) in list.iter().enumerate() {
        if let Item::Line(text) = item
            && let Some(label) = jump(text)
        {
            found.push((path.clone(), index, label.to_owned()));
        }
        for (slot, inner) in lists(item).into_iter().enumerate() {
            path.push((index, slot));
            find_jumps(inner, path, found);
            path.pop();
        }
    }
}

pub(super) fn find_label(list: &[Item], path: &mut Path, label: &str) -> Option<(Path, usize)> {
    for (index, item) in list.iter().enumerate() {
        if matches!(item, Item::Label(name) if name == label) {
            return Some((path.clone(), index));
        }
        for (slot, inner) in lists(item).into_iter().enumerate() {
            path.push((index, slot));
            let found = find_label(inner, path, label);
            path.pop();
            if found.is_some() {
                return found;
            }
        }
    }
    None
}

pub(super) fn remark(item: &Item) -> bool {
    matches!(item, Item::Line(text) if text.starts_with("//"))
}

/// What runs next at `index` of the list at `path`.
pub(super) fn point(tree: &Vec<Item>, path: &[(usize, usize)], index: usize) -> Point {
    let mut path = path.to_vec();
    let mut index = index;
    loop {
        let list = list_at(tree, &path);
        while (list.get(index))
            .is_some_and(|item| matches!(item, Item::Label(_) | Item::Case(_)) || remark(item))
        {
            index += 1;
        }
        if index < list.len() {
            return Point::Before(path, index);
        }
        let Some(&(parent, _)) = path.last() else {
            return Point::End;
        };
        let loops = matches!(
            list_at(tree, &path[..path.len() - 1])[parent],
            Item::Block {
                kind: Kind::Loop,
                ..
            }
        );
        if loops {
            return Point::EndOfBody(path);
        }
        path.pop();
        index = parent + 1;
    }
}

/// Whether control never runs on behind `list`.
pub(super) fn leaves(list: &[Item]) -> bool {
    match list.iter().rfind(|item| !remark(item)) {
        Some(Item::Line(text)) => {
            word(text, "return")
                // `f(1); return;`, and calls control does not come back from.
                || text.ends_with("; return;")
                || text == "__no_fallthrough();"
                || text == "__trap();"
                || word(text, "break")
                || word(text, "continue")
                || jump(text).is_some()
        }
        Some(Item::If {
            then_,
            else_: Some(else_),
            ..
        }) => leaves(then_) && leaves(else_),
        Some(Item::Block {
            kind: Kind::Loop,
            head,
            body,
            ..
        }) => ["while (true)", "for (;;)"].contains(&head.as_str()) && !breaks(body),
        _ => false,
    }
}

/// Whether a `break` in `list` belongs to the loop around it.
fn breaks(list: &[Item]) -> bool {
    list.iter().any(|item| match item {
        Item::Line(text) => word(text, "break"),
        Item::Block { .. } => false,
        _ => lists(item).into_iter().any(|inner| breaks(inner)),
    })
}

/// The statements from a label to the end of its list, or to the first behind
/// which control does not run on, and whether there is one. None where one of
/// them is none a tail may have.
fn collected(list: &[Item]) -> Option<(Vec<Item>, bool)> {
    let mut out: Vec<Item> = Vec::new();
    for item in list {
        if out.is_empty() && matches!(item, Item::Label(_)) {
            continue;
        }
        if !plain(item) {
            return None;
        }
        out.push(item.clone());
        if leaves(&out) {
            return Some((out, true));
        }
    }
    Some((out, false))
}

pub(super) fn plain(item: &Item) -> bool {
    match item {
        Item::Line(text) => !text.starts_with("//") && jump(text).is_none(),
        Item::If { then_, else_, .. } => (then_.iter().chain(else_.iter().flatten())).all(plain),
        _ => false,
    }
}

/// Whether a list has a line of its own that is the statement `text`.
fn has(list: &[Item], text: &str) -> bool {
    list.iter().any(|item| match item {
        Item::Line(line) => word(line, text),
        _ => lists(item).into_iter().any(|inner| has(inner, text)),
    })
}

/// The loop or `switch` a `break` (`continue`) in the list at `path` belongs
/// to.
fn holder<'a>(
    tree: &Vec<Item>,
    path: &'a [(usize, usize)],
    next: bool,
) -> Option<&'a [(usize, usize)]> {
    (0..path.len())
        .rev()
        .find_map(|at| match &list_at(tree, &path[..at])[path[at].0] {
            Item::Block { kind, .. } if !next || *kind != Kind::Switch => Some(&path[..=at]),
            _ => None,
        })
}

/// `text` without its remarks and literals.
fn code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for range in code_ranges(text) {
        out.push_str(&text[range]);
        out.push(' ');
    }
    out
}

/// The variables a line declares. Of the head of a `for` only what it starts
/// with declares any: `i < v1` is no `i<..> v1`.
pub(super) fn declared(text: &str) -> Vec<String> {
    let code = code(text);
    if let Some(head) = code.trim_start().strip_prefix("for (") {
        return declared_by(head.split(';').next().unwrap_or_default());
    }
    code.split(';').flat_map(declared_by).collect()
}

fn declared_by(statement: &str) -> Vec<String> {
    const STATEMENTS: [&str; 11] = [
        "return", "goto", "break", "continue", "else", "case", "delete", "if", "while", "switch",
        "for",
    ];
    let statement = statement.trim();
    let starts = |byte: u8| byte.is_ascii_alphabetic() || byte == b'_';
    if !statement.bytes().next().is_some_and(starts)
        || STATEMENTS.iter().any(|other| word(statement, other))
    {
        return Vec::new();
    }
    let mut depth = 0_i32;
    let mut end = statement.len();
    for (at, byte) in statement.bytes().enumerate() {
        match byte {
            b'<' => depth += 1,
            b'>' => depth -= 1,
            b'=' | b',' | b'(' | b'[' if depth == 0 => {
                end = at;
                break;
            }
            _ => {}
        }
    }
    let name_of = |text: &str| -> Option<String> {
        let text = text.trim_end();
        let from = text
            .bytes()
            .rposition(|byte| !ident_byte(byte))
            .map_or(0, |at| at + 1);
        let name = &text[from..];
        name.bytes()
            .next()
            .is_some_and(starts)
            .then(|| name.to_owned())
    };
    let head = &statement[..end];
    let mut out = Vec::new();
    // A comparison: `a < v1`.
    if depth != 0 {
        return out;
    }
    if statement[end..].starts_with('(') {
        // `int (__cdecl *f)(int) = ...`
        let inner = statement[end + 1..].split(')').next().unwrap_or_default();
        if head.ends_with(' ') && inner.contains('*') && !inner.contains(['(', ',', '-', '.']) {
            out.extend(name_of(inner));
        }
        return out;
    }
    if head.contains("->") || head.contains(['.', '+', '-', '/', '|', '^', '%', '!', ')']) {
        return out;
    }
    let Some(name) = name_of(head) else {
        return out;
    };
    let before = &head.trim_end()[..head.trim_end().len() - name.len()];
    if !before.ends_with([' ', '*', '&']) || before.trim().is_empty() {
        return out;
    }
    out.push(name);
    let mut depth = 0_i32;
    let mut from = None;
    for (at, byte) in statement.bytes().enumerate().skip(end) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => from = Some(at + 1),
            _ => {}
        }
        if from == Some(at + 1) {
            let rest = statement[at + 1..].trim_start_matches([' ', '*', '&']);
            let length = rest.bytes().take_while(|&byte| ident_byte(byte)).count();
            out.push(rest[..length].to_owned());
        }
    }
    out
}

/// What an item declares for the items behind it.
pub(super) fn declares(item: &Item) -> Vec<String> {
    match item {
        Item::Line(text) => declared(text),
        Item::Block {
            kind: Kind::Type,
            close,
            ..
        } => declared(&format!("struct {}", &close[1..])),
        _ => Vec::new(),
    }
}

/// Where the variable `name` is declared as seen from `index` of the list at
/// `path`. None for a parameter, a global or a function.
pub(super) fn seen(
    tree: &Vec<Item>,
    path: &[(usize, usize)],
    index: usize,
    name: &str,
) -> Option<(Path, usize)> {
    let mut path = path.to_vec();
    let mut index = index;
    loop {
        let list = list_at(tree, &path);
        if let Some(at) = (0..index.min(list.len()))
            .rev()
            .find(|&at| declares(&list[at]).iter().any(|other| other == name))
        {
            return Some((path, at));
        }
        let (parent, _) = path.pop()?;
        if let Item::Block { head, .. } = &list_at(tree, &path)[parent]
            && let Some(first) = head.strip_prefix("for (")
            && declared(first.split(';').next().unwrap_or_default())
                .iter()
                .any(|other| other == name)
        {
            return Some((path, parent));
        }
        index = parent;
    }
}

/// The names `list` reads or writes, and those it declares.
pub(super) fn mentions(list: &[Item], read: &mut Vec<String>, made: &mut Vec<String>) {
    for item in list {
        let text = match item {
            Item::Line(text) | Item::If { head: text, .. } | Item::Block { head: text, .. } => text,
            _ => continue,
        };
        made.extend(declares(item));
        let mut code = code(text);
        if let Item::Block { close, .. } = item {
            code.push_str(&self::code(close));
        }
        let bytes = code.as_bytes();
        let mut at = 0;
        while at < bytes.len() {
            if !ident_byte(bytes[at]) {
                at += 1;
                continue;
            }
            let from = at;
            while at < bytes.len() && ident_byte(bytes[at]) {
                at += 1;
            }
            let before = code[..from].trim_end();
            if !bytes[from].is_ascii_digit() && !before.ends_with('.') && !before.ends_with("->") {
                read.push(code[from..at].to_owned());
            }
        }
        for inner in lists(item) {
            mentions(inner, read, made);
        }
    }
}

/// A name the printer gives a variable, which is declared somewhere.
pub(crate) fn numbered(name: &str) -> bool {
    name.strip_prefix('v')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Whether each name of `tail`, which stands at `from`, is the same variable
/// at `to`, and those it declares are new there and in the rest of that list.
fn same_names(
    tree: &Vec<Item>,
    tail: &[Item],
    from: (&Path, usize),
    to: (&Path, usize),
    earlier: &mut Vec<String>,
) -> bool {
    let (mut read, mut made) = (Vec::new(), Vec::new());
    mentions(tail, &mut read, &mut made);
    read.sort_unstable();
    read.dedup();
    let mut once = made.clone();
    once.sort_unstable();
    once.dedup();
    if once.len() != made.len()
        || read.iter().any(|name| earlier.contains(name))
        || made
            .iter()
            .any(|name| seen(tree, to.0, list_at(tree, to.0).len(), name).is_some())
    {
        return false;
    }
    let same = read.iter().filter(|name| !made.contains(name)).all(|name| {
        let there = seen(tree, from.0, from.1, name);
        (there.is_some() || !numbered(name)) && there == seen(tree, to.0, to.1, name)
    });
    earlier.append(&mut made);
    same
}

/// The tree with the tail behind `label` in the place of the jump to it at
/// `index` of the list at `path`.
fn replaced(
    tree: &Vec<Item>,
    path: &Path,
    index: usize,
    label: &str,
    void: bool,
) -> Option<Vec<Item>> {
    let (home, at) = find_label(tree, &mut Vec::new(), label)?;
    let list = list_at(tree, &home);
    let (mut tail, mut left) = collected(&list[at + 1..])?;
    let mut declared = Vec::new();
    if !same_names(tree, &tail, (&home, at), (path, index), &mut declared) {
        return None;
    }
    // What runs behind the label's list, and behind the jump's.
    let next = point(tree, &home, list.len());
    let mut wrapped = false;
    if !left && (tail.is_empty() || point(tree, path, index + 1) != next) {
        let around = path
            .split_last()
            .map(|(&(parent, _), outer)| (parent, outer));
        let (parent, outer) = around.unwrap_or((0, &[]));
        let behind = list_at(tree, outer);
        wrapped = !tail.is_empty()
            && around.is_some()
            && matches!(behind[parent], Item::If { .. })
            && index + 1 == list_at(tree, path).len()
            && parent + 1 < behind.len()
            && !behind[parent + 1..]
                .iter()
                .any(|item| matches!(item, Item::Case(_)))
            && point(tree, outer, behind.len()) == next;
        if !wrapped {
            // On to the end of the function.
            let mut inner = home.clone();
            while let Some((parent, _)) = inner.pop() {
                let list = list_at(tree, &inner);
                if left || !matches!(list[parent], Item::If { .. }) {
                    return None;
                }
                let (more, ends) = collected(&list[parent + 1..])?;
                if !same_names(
                    tree,
                    &more,
                    (&inner, parent + 1),
                    (path, index),
                    &mut declared,
                ) {
                    return None;
                }
                tail.extend(more);
                left = ends;
                if left {
                    break;
                }
            }
            if !left {
                if !void {
                    return None;
                }
                tail.push(Item::Line("return;".to_owned()));
            }
        }
    }
    // A `case` behind a variable jumps past what it starts with.
    if !declared.is_empty()
        && (list_at(tree, path)[index..].iter()).any(|item| matches!(item, Item::Case(_)))
    {
        return None;
    }
    if printed(&tail).len() > MAX_TAIL
        || has(&tail, "break") && holder(tree, &home, false) != holder(tree, path, false)
        || has(&tail, "continue") && holder(tree, &home, true) != holder(tree, path, true)
    {
        return None;
    }
    let mut out = tree.clone();
    let long = tail.len() != 1 || tail.iter().any(|item| !declares(item).is_empty());
    list_at_mut(&mut out, path)?.splice(index..=index, tail);
    if let Some((&(parent, slot), outer)) = path.split_last() {
        let behind = list_at_mut(&mut out, outer)?;
        let rest = if wrapped {
            behind.split_off(parent + 1)
        } else {
            Vec::new()
        };
        if let Item::If {
            then_,
            else_,
            short,
            ..
        } = &mut behind[parent]
        {
            *short &= !long && !wrapped;
            if wrapped {
                let other = match slot {
                    0 => else_.get_or_insert_default(),
                    _ => then_,
                };
                // A variable of the arm is none of what goes behind it.
                let mut read = Vec::new();
                mentions(&rest, &mut read, &mut Vec::new());
                if (other.iter().flat_map(declares)).any(|name| read.contains(&name)) {
                    return None;
                }
                other.extend(rest);
            }
        }
    }
    unnamed(&mut out, label)?;
    Some(out)
}

/// Take out a label no jump names any more, and what only the jump reached.
pub(super) fn unnamed(tree: &mut Vec<Item>, label: &str) -> Option<()> {
    let mut jumps = HashMap::new();
    count_jumps(tree, &mut jumps);
    if jumps.contains_key(label) {
        return Some(());
    }
    let (home, at) = find_label(tree, &mut Vec::new(), label)?;
    let list = list_at_mut(tree, &home)?;
    list.remove(at);
    if at == 0 || !leaves(&list[..at]) {
        return Some(());
    }
    let end = (at..list.len())
        .find(|&end| matches!(list[end], Item::Label(_) | Item::Case(_)))
        .unwrap_or(list.len());
    let gone: Vec<Item> = list.drain(at..end).collect();
    let mut inner = HashMap::new();
    count_jumps(&gone, &mut inner);
    let mut labels = Vec::new();
    names(&gone, &mut labels);
    let mut read = Vec::new();
    mentions(&list[at..], &mut read, &mut Vec::new());
    (inner.is_empty()
        && labels.is_empty()
        && !(gone.iter().flat_map(declares)).any(|name| read.contains(&name)))
    .then_some(())
}

#[cfg(test)]
#[path = "tail_copies_tests.rs"]
mod tests;
