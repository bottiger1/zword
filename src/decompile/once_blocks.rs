//! `do { .. } while (0);` as plain `if`s (the `--readable` view).
//!
//! The layout prints jumps to one place behind them as `break`s of a block
//! that runs once. Where the ways that leave the block and the ways that run
//! on are different arms, the `if`s say it alone:
//!
//! ```c
//! do { if (a) { X; break; } R } while (0); Y     if (a) { X } else { R } Y
//! ```
//!
//! Where control never runs off the end of the block, only its `break`s lead
//! to the code behind it. The one `break` there is takes that code in:
//!
//! ```c
//! do { A; if (b) break; T return; } while (0); Y return;
//! A; if (b) { Y return; } T return;
//! ```
//!
//! And where that code jumps back into the block, the ways change places: a
//! `break` leads to the label, and the other ways run on to the code.
//!
//! ```c
//! do { if (a) { X; break; } Z; L: T return; } while (0); Y; goto L;
//! do { if (a) { X } else { Z; break; } Y } while (0); T return;
//! ```
//!
//! No line is written twice, and no `break` becomes a `goto`. The new text has
//! to pass [`same_order::same_statements`], each name in it has to be the
//! variable it was ([`Names`]), and no jump may pass what a variable starts
//! with that passed it before not. It is taken only where it has no more
//! lines, no more `goto`s and no deeper block than the old one, and where it
//! has as many `goto`s its lines together are not further in.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::equal_ends::{chain, settle};
use super::jump_tests::kind_of;
use super::same_order;
use super::tail_copies::{
    Item, Kind, Path, declared, declares, jump, jumps_to, leaves, list_at, list_at_mut, lists,
    mentions, printed, remark, word,
};
use super::truth::Bools;

/// Blocks taken out of one function.
const MAX_ROUNDS: usize = 64;
/// What the head of an `if` starts with whose arms changed.
const TOUCHED: char = '\u{2}';

/// Write the blocks of `tree` that need none as `if`s. `own` are the names of
/// the function's parameters. Whether any was.
pub(super) fn apply(tree: &mut Vec<Item>, own: &[String], bools: &Bools) -> bool {
    let mut changed = false;
    for _ in 0..MAX_ROUNDS {
        let mut blocks = Vec::new();
        find(tree, &mut Vec::new(), &mut blocks);
        if blocks.is_empty() {
            break;
        }
        // The inmost first.
        let next = blocks.iter().rev().find_map(|(path, index)| {
            [plain, taken_in, turned]
                .iter()
                .find_map(|form| rewritten(tree, path, *index, form, own, bools))
        });
        let Some(next) = next else {
            break;
        };
        *tree = next;
        changed = true;
    }
    changed
}

fn find(list: &[Item], path: &mut Path, found: &mut Vec<(Path, usize)>) {
    for (index, item) in list.iter().enumerate() {
        if matches!(
            item,
            Item::Block {
                kind: Kind::Once,
                ..
            }
        ) {
            found.push((path.clone(), index));
        }
        for (slot, inner) in lists(item).into_iter().enumerate() {
            path.push((index, slot));
            find(inner, path, found);
            path.pop();
        }
    }
}

/// Changes a list with the block at an index; `bool`: whether the label the
/// code behind the block jumps to has other jumps. A form goes by the `if`s
/// and jumps alone, not by what the statements are.
type Form = fn(&mut Vec<Item>, usize, bool) -> Option<()>;

/// What [`proved`] is given: changes the list at a path.
pub(super) type Change<'a> = &'a dyn Fn(&mut Vec<Item>) -> Option<()>;

fn rewritten(
    tree: &Vec<Item>,
    path: &Path,
    index: usize,
    form: &Form,
    own: &[String],
    bools: &Bools,
) -> Option<Vec<Item>> {
    let named = match closing_jump(&list_at(tree, path)[index + 1..]) {
        Some((_, label)) => jumps_to(tree, label, 2),
        None => false,
    };
    let change = |list: &mut Vec<Item>| form(list, index, named);
    let next = proved(tree, path, &change, own, bools, false)?;
    let (was, now) = (Shape::of(tree), Shape::of(&next));
    (now.lines <= was.lines
        && now.gotos <= was.gotos
        && now.deepest <= was.deepest
        && (now.gotos < was.gotos || now.indented <= was.indented))
        .then_some(next)
}

/// `tree` with the list at `path` changed: every way runs the statements it
/// ran, in the same order, and every name is the variable it was. `copies`:
/// whether a statement may stand at several places then.
pub(super) fn proved(
    tree: &[Item],
    path: &[(usize, usize)],
    change: Change<'_>,
    own: &[String],
    bools: &Bools,
    copies: bool,
) -> Option<Vec<Item>> {
    let mut next = tree.to_vec();
    change(list_at_mut(&mut next, path)?)?;

    let old = numbered(tree, &mut 0);
    let mut new = old.clone();
    change(list_at_mut(&mut new, path)?)?;
    let (was, now) = (lines_of(&old), lines_of(&new));
    let places: HashMap<&str, usize> = (was.iter().enumerate())
        .map(|(at, line)| (line.trim_start(), at))
        .collect();
    let from: Vec<Option<usize>> = (now.iter())
        .map(|line| places.get(line.trim_start()).copied())
        .collect();
    let same = if copies {
        same_order::same_with_copies(&was, &now, &from)
    } else {
        same_order::same_statements(&was, &now, &from)
    };
    if !same {
        return None;
    }
    let (was, now) = (Names::of(tree, &old, own)?, Names::of(&next, &new, own)?);
    if was.meant != now.meant || !now.passed.is_subset(&was.passed) {
        return None;
    }

    let mut ifs = Vec::new();
    touched(&next, &mut Vec::new(), &mut ifs);
    for (path, index) in ifs.iter().rev() {
        let mut item = list_at(&next, path)[*index].clone();
        if let Item::If { head, .. } = &mut item {
            head.remove(0);
        }
        settle(&mut item, &|name| {
            kind_of(&next, path, *index, name, Some(bools))
        })?;
        list_at_mut(&mut next, path)?[*index] = item;
    }
    chain(&mut next);
    Some(next)
}

/// What a text must not have more of.
pub(super) struct Shape {
    pub(super) lines: usize,
    pub(super) gotos: usize,
    pub(super) deepest: usize,
    indented: usize,
}

impl Shape {
    pub(super) fn of(tree: &[Item]) -> Shape {
        let lines = printed(tree);
        let level = |line: &String| line.len() - line.trim_start().len();
        Shape {
            lines: lines.len(),
            gotos: (lines.iter()).filter(|line| line.contains("goto ")).count(),
            deepest: lines.iter().map(level).max().unwrap_or(0),
            indented: lines.iter().map(level).sum(),
        }
    }
}

/// Whether `now` has more lines than `was`, or a deeper block.
pub(super) fn grown(was: &[Item], now: &[Item]) -> bool {
    let (was, now) = (Shape::of(was), Shape::of(now));
    now.lines > was.lines || now.deepest > was.deepest
}

fn touched(list: &[Item], path: &mut Path, found: &mut Vec<(Path, usize)>) {
    for (index, item) in list.iter().enumerate() {
        if matches!(item, Item::If { head, .. } if head.starts_with(TOUCHED)) {
            found.push((path.clone(), index));
        }
        for (slot, inner) in lists(item).into_iter().enumerate() {
            path.push((index, slot));
            touched(inner, path, found);
            path.pop();
        }
    }
}

/// Whether nothing of `list` runs.
pub(super) fn empty(list: &[Item]) -> bool {
    list.iter().all(remark)
}

fn is_break(item: &Item) -> bool {
    matches!(item, Item::Line(text) if text == "break;")
}

/// The statements `text` of `list` that belong to a block around it.
fn count(list: &[Item], text: &str) -> usize {
    (list.iter())
        .map(|item| match item {
            Item::Line(line) => usize::from(word(line, text)),
            Item::If { .. } => lists(item).into_iter().map(|arm| count(arm, text)).sum(),
            Item::Block {
                kind: Kind::Switch,
                body,
                ..
            } if text == "continue" => count(body, text),
            _ => 0,
        })
        .sum()
}

fn breaks(list: &[Item]) -> bool {
    count(list, "break") > 0
}

/// The body of the block at `index` of `list`, which is left empty.
fn opened(list: &mut [Item], index: usize) -> Option<Vec<Item>> {
    let Some(Item::Block {
        kind: Kind::Once,
        body,
        ..
    }) = list.get_mut(index)
    else {
        return None;
    };
    // A `continue` of a loop around the block would not stand in it.
    (count(body, "continue") == 0).then(|| std::mem::take(body))
}

/// The end of what runs from the start of `list`, where control leaves there.
fn last_run(list: &[Item]) -> Option<usize> {
    (1..=list.len())
        .find(|&end| !remark(&list[end - 1]) && leaves(&list[..end]))
        .map(|end| end - 1)
}

/// The `goto` what runs from the start of `list` ends in, and its label.
fn closing_jump(list: &[Item]) -> Option<(usize, &str)> {
    let end = last_run(list)?;
    match &list[end] {
        Item::Line(text) => Some((end, jump(text)?)),
        _ => None,
    }
}

/// The first form of the module.
fn plain(list: &mut Vec<Item>, index: usize, _: bool) -> Option<()> {
    let mut body = opened(list, index)?;
    without_breaks(&mut body)?;
    list.splice(index..=index, body);
    Some(())
}

/// Takes the `break`s out of `list`: each goes on where control runs off the
/// end of it.
fn without_breaks(list: &mut Vec<Item>) -> Option<()> {
    let Some(at) = (list.iter()).position(|item| breaks(std::slice::from_ref(item))) else {
        return Some(());
    };
    if is_break(&list[at]) {
        list.remove(at);
        return empty(&list[at..]).then_some(());
    }
    let mut rest = list.split_off(at + 1);
    let last = empty(&rest);
    if !last {
        without_breaks(&mut rest)?;
    }
    let mut rest = Some(rest);
    for arm in arms(&mut list[at])? {
        if breaks(arm) {
            if !last && !leaves(arm) {
                return None;
            }
            without_breaks(arm)?;
        } else if !last && !leaves(arm) {
            // (A second arm that runs on would need a copy.)
            arm.extend(rest.take()?);
        }
    }
    match rest {
        Some(rest) if last => list.extend(rest),
        Some(_) => return None,
        None => {}
    }
    Some(())
}

/// Both arms of an `if`, which will be printed anew.
pub(super) fn arms(item: &mut Item) -> Option<[&mut Vec<Item>; 2]> {
    let Item::If {
        head,
        then_,
        else_,
        short,
        chained,
    } = item
    else {
        return None;
    };
    if !head.starts_with(TOUCHED) {
        head.insert(0, TOUCHED);
    }
    (*short, *chained) = (false, false);
    Some([then_, else_.get_or_insert_default()])
}

/// The label `named` in `list`, taken out where nothing else jumps there.
fn split_at_label(list: &mut Vec<Item>, label: &str, named: bool) -> Option<Vec<Item>> {
    let at = (list.iter()).position(|item| matches!(item, Item::Label(name) if name == label))?;
    let mut rest = list.split_off(at);
    if !named {
        rest.remove(0);
    }
    Some(rest)
}

/// The second form of the module.
fn taken_in(list: &mut Vec<Item>, index: usize, named: bool) -> Option<()> {
    let mut body = opened(list, index)?;
    if count(&body, "break") != 1 || !leaves(&body) {
        return None;
    }
    let end = index + 1 + last_run(&list[index + 1..])?;
    let behind: Vec<Item> = list.drain(index + 1..=end).collect();
    // (A `break` in it belongs to what is around the block.)
    if let Some((at, label)) = closing_jump(&behind).filter(|_| !breaks(&behind)) {
        let label = label.to_owned();
        let mut short = body.clone();
        if let Some(rest) = split_at_label(&mut short, &label, named) {
            // Its jump goes where control comes to without one.
            let mut inner = behind.clone();
            inner[at] = Item::Line("break;".to_owned());
            if breaks(&short) && instead(&mut short, &inner) && without_breaks(&mut short).is_some()
            {
                short.extend(rest);
                list.splice(index..=index, short);
                return Some(());
            }
        }
    }
    instead(&mut body, &behind).then_some(())?;
    list.splice(index..=index, body);
    Some(())
}

/// Put `code` in the place of the `break` in `list`.
fn instead(list: &mut Vec<Item>, code: &[Item]) -> bool {
    for at in 0..list.len() {
        if is_break(&list[at]) {
            list.splice(at..=at, code.iter().cloned());
            return true;
        }
        if breaks(std::slice::from_ref(&list[at])) {
            return arms(&mut list[at])
                .is_some_and(|arms| arms.into_iter().any(|arm| instead(arm, code)));
        }
    }
    false
}

/// The third form of the module.
fn turned(list: &mut Vec<Item>, index: usize, named: bool) -> Option<()> {
    let mut body = opened(list, index)?;
    if !breaks(&body) || !leaves(&body) {
        return None;
    }
    let (at, label) = closing_jump(&list[index + 1..])?;
    let label = label.to_owned();
    let rest = split_at_label(&mut body, &label, named)?;
    if breaks(&rest) {
        return None;
    }
    let mut behind: Vec<Item> = list.drain(index + 1..=index + 1 + at).collect();
    behind.pop();
    // A `break` of what is around the block would be one of the block.
    if breaks(&behind) || count(&behind, "continue") > 0 {
        return None;
    }
    change_places(inmost(&mut body)?, behind)?;
    let once = breaks(&body);
    if once {
        let Item::Block { body: inner, .. } = &mut list[index] else {
            return None;
        };
        *inner = body;
        list.splice(index + 1..index + 1, rest);
    } else {
        body.extend(rest);
        list.splice(index..=index, body);
    }
    Some(())
}

/// The inmost list with all `break`s of `list` behind which nothing runs.
fn inmost(list: &mut Vec<Item>) -> Option<&mut Vec<Item>> {
    let last = (list.iter()).rposition(|item| !remark(item))?;
    let total = count(list, "break");
    let deeper = match &list[last] {
        Item::If { then_, else_, .. } => [Some(then_), else_.as_ref()]
            .into_iter()
            .position(|arm| arm.is_some_and(|arm| count(arm, "break") == total)),
        _ => None,
    };
    match deeper {
        Some(slot) => inmost(arms(&mut list[last])?.into_iter().nth(slot)?),
        None => Some(list),
    }
}

/// The ways that `break` out of `list` run on to `behind`, and the ways that
/// ran off its end `break`.
fn change_places(list: &mut Vec<Item>, behind: Vec<Item>) -> Option<()> {
    exchange(list)?;
    list.extend(behind);
    Some(())
}

fn exchange(list: &mut Vec<Item>) -> Option<()> {
    let Some(at) = (list.iter()).position(|item| breaks(std::slice::from_ref(item))) else {
        if !leaves(list) {
            list.push(Item::Line("break;".to_owned()));
        }
        return Some(());
    };
    if is_break(&list[at]) {
        list.remove(at);
        return empty(&list[at..]).then_some(());
    }
    let rest = list.split_off(at + 1);
    let last = empty(&rest);
    let mut rest = Some(rest);
    for arm in arms(&mut list[at])? {
        if breaks(arm) {
            if !last && !leaves(arm) {
                return None;
            }
            exchange(arm)?;
        } else if !leaves(arm) {
            if !last {
                arm.extend(rest.take()?);
            }
            exchange(arm)?;
        }
    }
    match rest {
        Some(rest) if last => list.extend(rest),
        Some(_) => return None,
        None => {}
    }
    Some(())
}

/// `list` with a number of its own in the place of what each item runs.
fn numbered(list: &[Item], next: &mut usize) -> Vec<Item> {
    fn name(next: &mut usize) -> String {
        *next += 1;
        format!("n{next}()")
    }
    let mut out = Vec::new();
    for item in list {
        let new = match item {
            Item::Line(text) if remark(item) || text == "return;" || jump(text).is_some() => {
                item.clone()
            }
            Item::Line(text) if word(text, "break") || word(text, "continue") => item.clone(),
            Item::Line(text) => {
                let value = word(text, "return");
                Item::Line(match (value, leaves(std::slice::from_ref(item))) {
                    (true, _) => format!("return {};", name(next)),
                    (_, true) => format!("{}; return;", name(next)),
                    (_, false) => format!("{};", name(next)),
                })
            }
            Item::Label(_) | Item::Case(_) => item.clone(),
            Item::If {
                then_,
                else_,
                short,
                chained,
                ..
            } => {
                let head = format!("if ({})", name(next));
                Item::If {
                    head,
                    then_: numbered(then_, next),
                    else_: else_.as_ref().map(|arm| numbered(arm, next)),
                    short: *short,
                    chained: *chained,
                }
            }
            Item::Block {
                kind,
                head,
                body,
                close,
            } => {
                let endless = ["while (true)", "for (;;)"].contains(&head.as_str());
                let (head, close) = match (kind, head.as_str()) {
                    (Kind::Once | Kind::Type, _) => (head.clone(), close.clone()),
                    (Kind::Loop, "do") => (head.clone(), format!("}} while ({});", name(next))),
                    (Kind::Loop, _) if endless => ("while (true)".to_owned(), close.clone()),
                    (Kind::Loop, _) => (format!("while ({})", name(next)), close.clone()),
                    (Kind::Switch, _) => (format!("switch ({})", name(next)), close.clone()),
                };
                if *kind == Kind::Type {
                    // (A declaration: it has a number and no body.)
                    out.push(Item::Line(format!("{};", name(next))));
                    continue;
                }
                Item::Block {
                    kind: *kind,
                    head,
                    body: numbered(body, next),
                    close,
                }
            }
        };
        out.push(new);
    }
    out
}

/// The lines of a tree of [`numbered`], each `if` in one form.
fn lines_of(tree: &[Item]) -> Vec<String> {
    fn simple(list: &[Item]) -> Vec<Item> {
        list.iter()
            .map(|item| match item {
                Item::If {
                    head, then_, else_, ..
                } => Item::If {
                    head: head.trim_start_matches(TOUCHED).to_owned(),
                    // (An arm without a line would come second in the order.)
                    then_: if then_.is_empty() {
                        vec![Item::Line(";".to_owned())]
                    } else {
                        simple(then_)
                    },
                    else_: (else_.as_ref())
                        .filter(|arm| !arm.is_empty())
                        .map(|arm| simple(arm)),
                    short: false,
                    chained: false,
                },
                Item::Block {
                    kind,
                    head,
                    body,
                    close,
                } => Item::Block {
                    kind: *kind,
                    head: head.clone(),
                    body: simple(body),
                    close: close.clone(),
                },
                _ => item.clone(),
            })
            .collect()
    }
    printed(&simple(tree))
}

/// A name and the line that declares it.
type Meant = (String, Option<usize>);

/// What the names of a text mean.
#[derive(Default)]
struct Names {
    /// By the number of a line, each name it uses and the line that declares
    /// it; for a line that stands at several places, what they say that
    /// differs.
    meant: BTreeMap<usize, BTreeSet<Vec<Meant>>>,
    /// A label or `case`, and the line that gives a variable its first value
    /// between it and a jump there.
    passed: BTreeSet<(String, usize)>,
    /// What is seen at a label, and at the jumps.
    labels: Vec<(String, BTreeSet<usize>)>,
    jumps: Vec<(String, BTreeSet<usize>)>,
}

/// The names of one list: the line that declares it, and whether with a value.
type Scope = HashMap<String, (usize, bool)>;

impl Names {
    /// The names of `tree`, whose lines have the numbers of `numbers`. None
    /// where one list declares a name twice, or the outer one a parameter.
    fn of(tree: &[Item], numbers: &[Item], own: &[String]) -> Option<Names> {
        let mut names = Names::default();
        let mut scopes = vec![Scope::new()];
        names.list(tree, numbers, &mut scopes)?;
        if own.iter().any(|name| scopes[0].contains_key(name)) {
            return None;
        }
        for (label, there) in &names.labels {
            for (_, here) in names.jumps.iter().filter(|(name, _)| name == label) {
                let passed = there.difference(here).map(|&line| (label.clone(), line));
                names.passed.extend(passed);
            }
        }
        Some(names)
    }

    fn uses(&mut self, item: &Item, number: usize, scopes: &[Scope]) {
        let mut read = Vec::new();
        mentions(std::slice::from_ref(item), &mut read, &mut Vec::new());
        let meant = read.into_iter().map(|name| {
            let line = (scopes.iter().rev()).find_map(|scope| scope.get(&name));
            let line = line.map(|&(line, _)| line);
            (name, line)
        });
        self.meant
            .entry(number)
            .or_default()
            .insert(meant.collect());
    }

    fn list(&mut self, list: &[Item], numbers: &[Item], scopes: &mut Vec<Scope>) -> Option<()> {
        if list.len() != numbers.len() {
            return None;
        }
        let number = |text: &str| -> Option<usize> {
            let rest = text.split_once('n')?.1;
            // (`return n7();`)
            let rest = rest.strip_prefix(" n").unwrap_or(rest);
            rest.split_once('(')?.0.parse().ok()
        };
        for (item, same) in list.iter().zip(numbers) {
            match (item, same) {
                (Item::Line(text), Item::Line(_)) if jump(text).is_some() => {
                    self.jumps.push((jump(text)?.to_owned(), values(scopes)));
                }
                (Item::Label(label), Item::Label(_)) => {
                    self.labels.push((label.clone(), values(scopes)));
                }
                (Item::Case(text), Item::Case(_)) => {
                    let here = values(&scopes[scopes.len() - 1..]);
                    self.passed
                        .extend(here.into_iter().map(|line| (text.clone(), line)));
                }
                (Item::Line(_), Item::Line(text))
                | (
                    Item::Block {
                        kind: Kind::Type, ..
                    },
                    Item::Line(text),
                ) => {
                    let Some(number) = number(text) else {
                        continue;
                    };
                    let valued = matches!(item, Item::Line(text) if text.contains('='));
                    for name in declares(item) {
                        let scope = scopes.last_mut()?;
                        if scope.insert(name, (number, valued)).is_some() {
                            return None;
                        }
                    }
                    self.uses(item, number, scopes);
                }
                (
                    Item::If {
                        head, then_, else_, ..
                    },
                    Item::If {
                        head: same,
                        then_: same_then,
                        else_: same_else,
                        ..
                    },
                ) => {
                    let alone = Item::Line(head.trim_start_matches(TOUCHED).to_owned());
                    self.uses(&alone, number(same.split_once('(')?.1)?, scopes);
                    let none = Vec::new();
                    let arms = [
                        (then_, same_then),
                        (
                            else_.as_ref().unwrap_or(&none),
                            same_else.as_ref().unwrap_or(&none),
                        ),
                    ];
                    for (arm, same) in arms {
                        scopes.push(Scope::new());
                        self.list(arm, same, scopes)?;
                        scopes.pop();
                    }
                }
                (
                    Item::Block {
                        head, body, close, ..
                    },
                    Item::Block {
                        head: same_head,
                        body: same,
                        close: same_close,
                        ..
                    },
                ) => {
                    let line = (number(same_head.split_once('(').map_or("", |(_, rest)| rest)))
                        .or_else(|| {
                            number(same_close.split_once('(').map_or("", |(_, rest)| rest))
                        });
                    let mut scope = Scope::new();
                    if let Some(line) = line {
                        if head.starts_with("for (") {
                            for name in declared(head) {
                                scope.insert(name, (line, true));
                            }
                        }
                        scopes.push(scope);
                        self.uses(&Item::Line(format!("{head} {close}")), line, scopes);
                    } else {
                        scopes.push(scope);
                    }
                    scopes.push(Scope::new());
                    self.list(body, same, scopes)?;
                    scopes.truncate(scopes.len() - 2);
                }
                _ => return None,
            }
        }
        Some(())
    }
}

/// The lines that give the variables of `scopes` their first value.
fn values(scopes: &[Scope]) -> BTreeSet<usize> {
    (scopes.iter().flat_map(HashMap::values))
        .filter_map(|&(line, valued)| valued.then_some(line))
        .collect()
}

#[cfg(test)]
#[path = "once_blocks_tests.rs"]
mod tests;
