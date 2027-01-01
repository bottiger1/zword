//! Jumps out of an arm to code that could stand right behind its `if` (the
//! `--readable` view, [`super::guesses`]).
//!
//! Where several tests of one arm lead to the code of the other, the layout
//! keeps the code there and jumps to it:
//!
//! ```c
//! if (a) { X; if (b) goto L; Y; if (c) goto L; Z } else { U; L: T } R
//! ```
//!
//! With `T` behind the `if` the ways that jumped run on to it, and the one
//! that did not leaves by itself, as `if (..) continue;` does in the source:
//!
//! ```c
//! if (a) { X; if (!b) { Y; if (!c) { Z; R } } } else { U } T R
//! ```
//!
//! `R` is then the one line that runs up to a `return`, or the `continue;`,
//! `break;` or `return;` that the end of a loop's body, a `switch` or the
//! function stands for. A longer `R` is not printed again: `i++; continue;`
//! would hide that the loop is a `for`. Where `T` itself leaves, all of `R`
//! goes into the one way that runs it.
//!
//! Where the label stands behind the `if` already, in the same list, the ways
//! that do not jump get what stands between:
//!
//! ```c
//! if (a) { X; if (b) goto L; Y } Q L: T     if (a) { X; if (!b) { Y; Q } } else { Q } T
//! ```
//!
//! Here too, `Q` is one line where more than one way gets it.
//!
//! Where neither is possible, a `break;` or `continue;` that leads to the
//! same place takes the place of a jump, or, for at most [`MAX_JUMPS_AGAIN`]
//! jumps, the one line that runs from the label on, also where other jumps of
//! the function stay ([`super::tail_copies`] copies only where none does). A
//! longer tail is not printed again: a reader compares the copies.
//!
//! An arm that runs on into further statements from two sides stays as it is.
//! The new text has to pass [`super::once_blocks::proved`]: every way runs the
//! statements and tests it ran, in the same order, and each name is the
//! variable it was. It has fewer `goto`s, and no line further in than
//! [`MAX_LEVEL`] spaces unless the old one had such a line.

use std::collections::HashMap;

use super::equal_ends::Shared;
use super::once_blocks::{Shape, arms, empty, proved};
use super::tail_copies::{
    Item, Kind, MAX_LINES, Point, count_jumps, find_jumps, find_label, gives_nothing,
    in_front_of_pads, jump, leaves, list_at, list_at_mut, names, plain, point, printed, tree_of,
    unnamed,
};
use super::truth::Bools;
use super::unread_text::parameter_names;
use super::{call_pads, region_marks};

/// Jumps taken out of one function, and forms tried for it.
const MAX_ROUNDS: usize = 64;
const MAX_TRIED: usize = 1_000;
/// How many ways past a label may print one line again.
const MAX_ENDS: usize = 3;
/// How many jumps to one line may have it in their place.
const MAX_JUMPS_AGAIN: usize = 6;
/// Lines that may go further in with the way that runs them.
const MAX_MOVED: usize = 30;
/// Spaces in front of a line of the deepest block a new text may have: the
/// sixth in the body of the function.
const MAX_LEVEL: usize = 28;

/// Take such jumps out of the function `lines`.
pub(super) fn apply(lines: &mut Vec<String>, bools: &Bools) {
    if lines.len() > MAX_LINES
        || !lines.iter().any(|line| line.contains("goto "))
        || lines.iter().any(|line| call_pads::marked(line))
    {
        return;
    }
    in_front_of_pads(lines, |header, body, shared| {
        rewritten(header, body, shared, bools)
    });
}

fn rewritten(
    header: &str,
    lines: &[String],
    shared: &Shared,
    bools: &Bools,
) -> Option<Vec<String>> {
    let mut lines = lines.to_vec();
    if !region_marks::mark(&mut lines) {
        return None;
    }
    let mut tree = tree_of(header, &lines)?;
    let mut labels = Vec::new();
    names(&tree, &mut labels);
    let mut once = labels.clone();
    once.sort_unstable();
    once.dedup();
    if once.len() != labels.len() {
        return None;
    }
    let text = Text {
        own: &parameter_names(header),
        void: gives_nothing(header),
        shared,
        bools,
    };
    let mut tried = 0;
    let mut changed = false;
    for _ in 0..MAX_ROUNDS {
        let mut labels = Vec::new();
        names(&tree, &mut labels);
        let next = (labels.iter())
            .find_map(|label| text.moved(&tree, label, &mut tried))
            .or_else(|| (labels.iter()).find_map(|label| text.copied(&tree, label, &mut tried)));
        let Some(next) = next else {
            break;
        };
        tree = next;
        changed = true;
    }
    changed.then(|| {
        let mut out = printed(&tree);
        out.push("}".to_owned());
        out.iter_mut().for_each(region_marks::unmark);
        out
    })
}

/// What is known of the function beside its statements.
struct Text<'a> {
    own: &'a [String],
    /// Whether it gives nothing, so that its end is a `return;`.
    void: bool,
    shared: &'a Shared,
    bools: &'a Bools,
}

/// A change of the whole function.
type Change<'a> = &'a dyn Fn(&mut Vec<Item>) -> Option<()>;

/// The list and place of a jump, and what stands for it.
type Run<'a> = (&'a [(usize, usize)], usize, Vec<Item>);

/// Where a label stands.
struct Home<'a> {
    label: &'a str,
    path: &'a [(usize, usize)],
    at: usize,
}

/// How many jumps to `label` are in `list`.
fn count(list: &[Item], label: &str) -> usize {
    let mut jumps = HashMap::new();
    count_jumps(list, &mut jumps);
    jumps.get(label).copied().unwrap_or(0)
}

impl Text<'_> {
    /// `tree` with fewer jumps to `label`, whose code goes behind them.
    fn moved(&self, tree: &Vec<Item>, label: &str, tried: &mut usize) -> Option<Vec<Item>> {
        let (path, at) = find_label(tree, &mut Vec::new(), label)?;
        let home = Home {
            label,
            path: &path,
            at,
        };
        let all = count(tree, label);
        // The label behind the jumps, in one list; the last of them first.
        let list = list_at(tree, &path);
        for from in (0..at).rev() {
            let jumps = count(std::slice::from_ref(&list[from]), label);
            if jumps == 0 {
                continue;
            }
            let change = |tree: &mut Vec<Item>| home.behind(tree, from, jumps < all);
            if let Some(next) = self.formed(tree, &change, tried) {
                return Some(next);
            }
        }
        // The label in an arm, the jumps in another.
        for depth in (0..path.len()).rev() {
            let (from, slot) = path[depth];
            let list = list_at(tree, &path[..depth]);
            let Item::If { then_, else_, .. } = &list[from] else {
                break;
            };
            let other = [else_.as_ref(), Some(then_)][slot];
            if other.is_none_or(|other| count(other, label) == 0) {
                continue;
            }
            let named = count(std::slice::from_ref(&list[from]), label) < all;
            let change = |tree: &mut Vec<Item>| home.in_an_arm(tree, depth, named, self.void);
            if let Some(next) = self.formed(tree, &change, tried) {
                return Some(next);
            }
        }
        None
    }

    /// `tree` with the few statements from `label` on in the place of each
    /// jump there.
    fn copied(&self, tree: &[Item], label: &str, tried: &mut usize) -> Option<Vec<Item>> {
        let change = |tree: &mut Vec<Item>| written_again(tree, label, self.void);
        self.formed(tree, &change, tried)
    }

    fn formed(&self, tree: &[Item], change: Change<'_>, tried: &mut usize) -> Option<Vec<Item>> {
        *tried += 1;
        if *tried > MAX_TRIED {
            return None;
        }
        let next = proved(tree, &[], change, self.own, self.bools, true)?;
        let (was, now) = (Shape::of(tree), Shape::of(&next));
        (now.gotos < was.gotos
            && now.deepest <= was.deepest.max(MAX_LEVEL)
            && region_marks::held(&next)
            && self.shared.kept(&printed(tree), &printed(&next)))
        .then_some(next)
    }
}

/// What runs from `from` of the list at `path` on, up to where control leaves
/// or comes to `until`.
fn onward(
    tree: &Vec<Item>,
    path: &[(usize, usize)],
    from: usize,
    until: Option<&Point>,
    void: bool,
) -> Option<Vec<Item>> {
    let mut out: Vec<Item> = Vec::new();
    let (mut path, mut from) = (path.to_vec(), from);
    loop {
        let list = list_at(tree, &path);
        for (at, item) in list.iter().enumerate().skip(from) {
            if matches!(item, Item::Label(_)) {
                continue;
            }
            if until.is_some_and(|until| *until == point(tree, &path, at)) {
                return Some(out);
            }
            if !plain(item) || out.len() > 1 {
                return None;
            }
            out.push(item.clone());
            if leaves(&out) {
                return Some(out);
            }
        }
        if until.is_some_and(|until| *until == point(tree, &path, list.len())) {
            return Some(out);
        }
        let Some((parent, _)) = path.pop() else {
            out.push(Item::Line("return;".to_owned()));
            return void.then_some(out);
        };
        let last = match &list_at(tree, &path)[parent] {
            Item::If { .. } => {
                from = parent + 1;
                continue;
            }
            Item::Block { kind, .. } => match kind {
                Kind::Loop => "continue;",
                Kind::Once | Kind::Switch => "break;",
                Kind::Type => return None,
            },
            _ => return None,
        };
        out.push(Item::Line(last.to_owned()));
        return Some(out);
    }
}

/// The `break;` or `continue;` that leads from the list at `path` to `to`.
fn way_out(tree: &Vec<Item>, path: &[(usize, usize)], to: &Point) -> Option<&'static str> {
    let mut switch = false;
    for depth in (0..path.len()).rev() {
        let Item::Block { kind, .. } = &list_at(tree, &path[..depth])[path[depth].0] else {
            continue;
        };
        if *kind == Kind::Loop && *to == Point::EndOfBody(path[..=depth].to_vec()) {
            return Some("continue;");
        }
        if !switch && *to == point(tree, &path[..depth], path[depth].0 + 1) {
            return Some("break;");
        }
        if *kind != Kind::Switch {
            return None;
        }
        switch = true;
    }
    None
}

/// Puts a way out in the place of the jumps to `label` that have one, and else
/// the statements from the label on in the place of each.
fn written_again(tree: &mut Vec<Item>, label: &str, void: bool) -> Option<()> {
    let (home, at) = find_label(tree, &mut Vec::new(), label)?;
    let mut sites = Vec::new();
    find_jumps(tree, &mut Vec::new(), &mut sites);
    sites.retain(|(_, _, name)| name == label);
    let all = sites.len();
    let to = point(tree, &home, at);
    let mut runs: Vec<Run<'_>> = (sites.iter())
        .filter_map(|(path, index, _)| {
            let out = way_out(tree, path, &to)?;
            Some((&path[..], *index, vec![Item::Line(out.to_owned())]))
        })
        .collect();
    if runs.is_empty() {
        for (path, index, _) in &sites {
            let run = end_from(tree, &home, at, (path, index + 1), void)?;
            runs.push((path, *index, run));
        }
        if runs.is_empty()
            || runs.len() > MAX_JUMPS_AGAIN
            || runs.iter().any(|(_, _, run)| printed(run).len() > 1)
        {
            return None;
        }
    }
    let left = runs.len() < all;
    // From the last, so that the places of the others stay. (A run holds no
    // jump.)
    let mut out = tree.clone();
    for (path, index, run) in runs.into_iter().rev() {
        let list = match path.split_last() {
            Some((&(parent, slot), outer)) => {
                let item = &mut list_at_mut(&mut out, outer)?[parent];
                match item {
                    Item::If { .. } => arms(item)?.into_iter().nth(slot)?,
                    _ => list_at_mut(&mut out, path)?,
                }
            }
            None => &mut out,
        };
        list.splice(index..=index, run);
    }
    if !left {
        unnamed(&mut out, label)?;
    }
    *tree = out;
    Some(())
}

/// The statements from `at` of the list at `home` on, for a jump in front of
/// `behind`.
fn end_from(
    tree: &Vec<Item>,
    home: &[(usize, usize)],
    at: usize,
    (path, behind): (&[(usize, usize)], usize),
    void: bool,
) -> Option<Vec<Item>> {
    let next = point(tree, path, behind);
    let mut run = onward(tree, home, at, Some(&next), void)?;
    // `if (c) { X; break; } break;`
    let then = onward(tree, path, behind, None, void).unwrap_or_default();
    if let ([.., Item::Line(one)], [Item::Line(other)]) = (&run[..], &then[..])
        && one == other
    {
        run.pop();
    }
    (!run.is_empty()).then_some(run)
}

impl Home<'_> {
    /// The label stands in an arm of the `if` the path leads through at
    /// `depth`, the jumps in the other.
    fn in_an_arm(&self, tree: &mut Vec<Item>, depth: usize, named: bool, void: bool) -> Option<()> {
        let (from, _) = self.path[depth];
        let outer = &self.path[..depth];
        let mut ends = Ends::new(self.label);
        let moved = leaves(&list_at(tree, self.path)[self.at..]);
        if !moved {
            ends.fill = onward(tree, outer, from + 1, None, void)?;
        }
        let list = list_at_mut(tree, outer)?;
        let mut rest = list.split_off(from + 1);
        if moved {
            // Only the way that does not jump runs on behind the `if`.
            ends.most = 1;
            let end = (1..=rest.len()).find(|&end| leaves(&rest[..end]))?;
            ends.fill = rest.drain(..end).collect();
            if !may_move(&ends.fill) {
                return None;
            }
        }
        let mut tail = ends.open(list.last_mut()?, &self.path[depth..], self.at)?;
        if ends.count == 0 || !moved && printed(&ends.fill).len() > 1 {
            return None;
        }
        if !named {
            tail.remove(0);
        }
        flatten(list)?;
        list.extend(tail);
        list.extend(rest);
        Some(())
    }

    /// The label stands behind the item `from`, which has the jumps, in the
    /// same list.
    fn behind(&self, tree: &mut Vec<Item>, from: usize, named: bool) -> Option<()> {
        let list = list_at_mut(tree, self.path)?;
        let mut tail = list.split_off(self.at);
        let between = list.split_off(from + 1);
        if empty(&between) || !may_move(&between) {
            return None;
        }
        let mut ends = Ends::new(self.label);
        if !between.iter().all(plain) {
            ends.most = 1;
        }
        let size = printed(&between).len();
        ends.fill = between;
        for arm in arms(list.last_mut()?)? {
            ends.exchange(arm)?;
        }
        flatten(list)?;
        if ends.count == 0 || ends.count > 1 && size > 1 {
            return None;
        }
        if !named {
            tail.remove(0);
        }
        list.extend(tail);
        Some(())
    }
}

/// Whether `list` may go further in.
fn may_move(list: &[Item]) -> bool {
    printed(list).len() <= MAX_MOVED && !list.iter().any(|item| matches!(item, Item::Case(_)))
}

/// The ends of the ways through an arm change: those that jump to `label` run
/// on behind it, those that ran on get `fill`.
struct Ends<'a> {
    label: &'a str,
    fill: Vec<Item>,
    /// How many got it, and may.
    count: usize,
    most: usize,
}

impl<'a> Ends<'a> {
    fn new(label: &'a str) -> Self {
        Ends {
            label,
            fill: Vec::new(),
            count: 0,
            most: MAX_ENDS,
        }
    }

    fn has_jump(&self, list: &[Item]) -> bool {
        count(list, self.label) > 0
    }

    /// Takes what stands from the label on out of the arm of `item` that
    /// `arm` leads to.
    fn open(&mut self, item: &mut Item, arm: &[(usize, usize)], at: usize) -> Option<Vec<Item>> {
        let (&(_, slot), deeper) = arm.split_first()?;
        let [then_, else_] = arms(item)?;
        let (home, other) = if slot == 0 {
            (then_, else_)
        } else {
            (else_, then_)
        };
        self.exchange(other)?;
        let Some(&(index, _)) = deeper.first() else {
            let tail = home.split_off(at);
            return (!self.has_jump(home)).then_some(tail);
        };
        if self.has_jump(&home[..index]) || !empty(&home[index + 1..]) {
            return None;
        }
        self.open(&mut home[index], deeper, at)
    }

    fn exchange(&mut self, list: &mut Vec<Item>) -> Option<()> {
        let Some(at) = (list.iter()).position(|item| self.has_jump(std::slice::from_ref(item)))
        else {
            if !leaves(list) {
                self.count += 1;
                if self.count > self.most {
                    return None;
                }
                list.extend(self.fill.iter().cloned());
            }
            return Some(());
        };
        if matches!(&list[at], Item::Line(text) if jump(text) == Some(self.label)) {
            list.remove(at);
            return empty(&list[at..]).then_some(());
        }
        let rest = list.split_off(at + 1);
        let last = empty(&rest);
        let mut rest = Some(rest);
        for arm in arms(&mut list[at])? {
            if self.has_jump(arm) {
                if !last && !leaves(arm) {
                    return None;
                }
                self.exchange(arm)?;
            } else if !leaves(arm) {
                if !last {
                    // (A second arm that runs on would need a copy.)
                    flatten(arm)?;
                    arm.extend(rest.take()?);
                }
                self.exchange(arm)?;
            }
        }
        match rest {
            Some(rest) if last => {
                flatten(list)?;
                list.extend(rest);
            }
            Some(_) => return None,
            None => flatten(list)?,
        }
        Some(())
    }
}

/// Where control leaves by one arm of the `if` at the end of `list`, the other
/// needs no braces: `if (c) { A } else { B }` is `if (c) { A } B`, and where
/// `B` is one statement that leaves, `if (!c) B A`.
fn flatten(list: &mut Vec<Item>) -> Option<()> {
    while let Some(Item::If {
        then_,
        else_: Some(else_),
        ..
    }) = list.last()
        && !empty(then_)
        && !empty(else_)
    {
        let slot = if leaves(then_) {
            1
        } else if leaves(else_) && printed(else_).len() == 1 {
            0
        } else {
            break;
        };
        let other = std::mem::take(arms(list.last_mut()?)?.into_iter().nth(slot)?);
        list.extend(other);
    }
    Some(())
}

#[cfg(test)]
#[path = "forward_jumps_tests.rs"]
mod tests;
