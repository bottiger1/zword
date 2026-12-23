//! Code in the order it runs (the readable-structure layer).
//!
//! The layout can leave a tail before the jumps to it, or behind the
//! `return` of the function that jumps into it and out of it again:
//!
//! ```c
//! if (c) { L: T; return; } R; goto L;          // T before the jump
//! while (c) { A; if (d) goto L; M: B } return; L: T; goto M;
//! ```
//!
//! [`ordered`] moves such code, whole, to where a reader meets it after the
//! jumps to it. Every rewrite keeps where control goes from each node:
//!
//! * [`tails_out`]: `if (c) { T } R` where neither `T` nor `R` runs off its
//!   end is `if (!c) { R } T`, or `if (c) goto L; R L: T`. Done where a jump
//!   in `R` goes to a label in `T`, or one before the `if` does and `R` is
//!   short.
//! * [`join_island`]: an island is a run of nodes that starts at a label,
//!   which the code before it does not fall into and whose end it does not
//!   run off. Only jumps reach it, so it may stand anywhere where neither
//!   its own `break`s and `continue`s nor its neighbours change meaning: at
//!   any point nothing falls into. One that ends in `goto M` moves in front
//!   of `M`, and the jump goes.
//! * [`sink_island`]: one that jumps from behind it reach moves to the end
//!   of its list, if nothing runs off that end.
//!
//! * [`inline_island`]: one that a single jump reaches goes where the jump
//!   is.
//! * [`jump_over`]: `if (c) goto L; S; goto L;` is `if (!c) { S } goto L;`.
//! * [`common_jump`]: a jump both arms of an `if` end in follows the `if`.
//! * [`sink_tail`]: `X; L: T; R` with a jump from `R` to `L` is `X; goto L;
//!   R; L: T`.
//! * [`runs_on`]: `if (c) { A; T } else { B } T`, with `T` never running off
//!   its end, is `if (c) { A } else { B } T`.
//! * [`arms_swapped`]: an `else` that jumps into the `then` goes first.
//!
//! No jump is led into a loop it was not in. The caller keeps the result
//! only where [`backward`] jumps, jumps and lines together are fewer.
//!
//! [`undecided`] drops tests whose outcome the branch that led there has
//! settled: the same value, tested again where only one outcome of the
//! first test leads.

use std::collections::{HashMap, HashSet};

use super::dom::{DomTree, NONE};
use super::emit::{Node, Stmt};
use super::hir::{BlockId, Function, Terminator, ValueId};
use super::structure_merge::{
    Lines, MAX_FOLD_DEPTH, Path, cost, count_gotos, escapes, find_goto, for_each_list,
    goto_targets, lands, leaves, list_at, list_at_mut, names_labels, same_code, shown, text_cost,
};

/// Rewrites made per function at most.
const MAX_MOVES: usize = 64;
/// Nodes of a tree above which it is left as it is.
pub(super) const MAX_NODES: usize = 40_000;
/// Dominators walked for one test.
const MAX_DOMINATORS: usize = 64;

/// Move code behind the jumps to it; whether anything moved. The labels
/// jumps name are set in `label_used`.
pub(super) fn ordered(nodes: &mut Vec<Node>, label_used: &mut [bool], kept: &[bool]) -> bool {
    if size(nodes) > MAX_NODES {
        return false;
    }
    label_once(nodes, label_used);
    let mut moved = false;
    for _ in 0..MAX_MOVES {
        goto_targets(nodes, label_used);
        prune(nodes, label_used, kept);
        if runs_on(nodes, &[], label_used, 0) {
            moved = true;
            continue;
        }
        if !jumps(nodes) {
            break;
        }
        if !(common_jump(nodes, label_used, 0)
            || jump_over(nodes, label_used, 0)
            || tails_out(nodes, label_used, 0)
            || inline_island(nodes, label_used)
            || join_island(nodes)
            || sink_island(nodes, label_used, 0)
            || sink_tail(nodes, 0))
        {
            break;
        }
        moved = true;
    }
    if moved {
        goto_targets(nodes, label_used);
    }
    moved
}

/// Leave out the labels no jump names that stand in several places (the
/// blocks a layout copies): a jump could not tell which it goes to.
pub(super) fn label_once(nodes: &mut Vec<Node>, used: &[bool]) {
    fn drop(list: &mut Vec<Node>, places: &HashMap<BlockId, u32>, used: &[bool]) {
        list.retain(|node| {
            !matches!(node, Node::Label(block) if places.get(block) != Some(&1)
                && !used.get(*block as usize).copied().unwrap_or(true))
        });
        for node in list {
            for_each_list(node, |_, inner| drop(inner, places, used));
        }
    }
    let places = places(nodes);
    if places.values().any(|&count| count > 1) {
        drop(nodes, &places, used);
    }
}

/// How often each label stands in a tree.
fn places(nodes: &[Node]) -> HashMap<BlockId, u32> {
    let mut labels = Vec::new();
    names(nodes, &mut labels, &mut Vec::new());
    let mut places = HashMap::new();
    for label in labels {
        *places.entry(label).or_default() += 1;
    }
    places
}

/// Whether every jump of a tree goes to one place.
pub(super) fn jumps_hold(nodes: &[Node]) -> bool {
    let places = places(nodes);
    let mut targets = Vec::new();
    names(nodes, &mut Vec::new(), &mut targets);
    targets.iter().all(|target| places.get(target) == Some(&1))
}

pub(super) fn size(nodes: &[Node]) -> usize {
    let mut total = nodes.len();
    for node in nodes {
        for list in lists(node) {
            total += size(list);
        }
    }
    total
}

/// The lists a node holds, by the slots of a [`Path`].
pub(super) fn lists(node: &Node) -> Vec<&[Node]> {
    match node {
        Node::If { then_, else_, .. } => vec![then_, else_],
        Node::While { prelude, body, .. } => vec![prelude, body],
        Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => vec![body],
        Node::Switch { cases, default, .. } => cases
            .iter()
            .map(|case| case.body.as_slice())
            .chain(default.as_deref())
            .collect(),
        _ => Vec::new(),
    }
}

/// Where a list ends in a copy of `next`, code that leaves and that no jump
/// goes into.
fn copy_of_next(list: &[Node], next: &[Node], used: &[bool]) -> Option<usize> {
    let counts = |node: &Node| !matches!(node, Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. }));
    let length = next.iter().filter(|node| counts(node)).count();
    if length == 0 || !leaves(list) || !shown(next) {
        return None;
    }
    let (start, _) = list
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, node)| counts(node))
        .nth(length - 1)?;
    (same_code(&list[start..], next) && !names_labels(&list[start..], used)).then_some(start)
}

/// An arm that ends in a copy of the code behind its `if`, and so leaves as
/// that does, runs on to it, and so does code right before what it ends in
/// a copy of. `next` is what follows the end of the list.
fn runs_on(list: &mut Vec<Node>, next: &[Node], used: &[bool], depth: usize) -> bool {
    if depth > MAX_FOLD_DEPTH {
        return false;
    }
    for end in 1..list.len() {
        if matches!(
            list[end - 1],
            Node::Exit { .. } | Node::Goto { .. } | Node::Break { .. } | Node::Continue { .. }
        ) && let Some(start) = copy_of_next(&list[..end], &list[end..], used)
        {
            list.drain(start..end);
            return true;
        }
    }
    for at in 0..list.len() {
        let (head, rest) = list.split_at_mut(at + 1);
        let Node::If { then_, else_, .. } = &mut head[at] else {
            let mut found = false;
            for_each_list(&mut head[at], |_, inner| {
                found = found || runs_on(inner, &[], used, depth + 1);
            });
            if found {
                return true;
            }
            continue;
        };
        let next = if shown(rest) { rest } else { next };
        for in_then in [true, false] {
            let (arm, other) = if in_then {
                (&mut *then_, &*else_)
            } else {
                (&mut *else_, &*then_)
            };
            if let Some(start) = copy_of_next(arm, next, used)
                && (shown(&arm[..start]) || shown(other))
            {
                arm.truncate(start);
                return true;
            }
        }
        if runs_on(then_, next, used, depth + 1) || runs_on(else_, next, used, depth + 1) {
            return true;
        }
    }
    false
}

fn jumps(nodes: &[Node]) -> bool {
    nodes
        .iter()
        .any(|node| matches!(node, Node::Goto { .. }) || lists(node).into_iter().any(jumps))
}

/// The labels of `nodes`, and the targets of their jumps.
fn names(nodes: &[Node], labels: &mut Vec<BlockId>, targets: &mut Vec<BlockId>) {
    for node in nodes {
        match node {
            Node::Label(block) => labels.push(*block),
            Node::Goto { target, .. } => targets.push(*target),
            _ => {}
        }
        for list in lists(node) {
            names(list, labels, targets);
        }
    }
}

/// Whether a jump in `from` goes to a label in `to`.
fn reaches(from: &[Node], to: &[Node]) -> bool {
    let (mut labels, mut targets) = (Vec::new(), Vec::new());
    names(from, &mut Vec::new(), &mut targets);
    if targets.is_empty() {
        return false;
    }
    names(to, &mut labels, &mut Vec::new());
    targets.iter().any(|target| labels.contains(target))
}

/// The jumps that go up the text.
pub(super) fn backward(nodes: &[Node]) -> u32 {
    fn walk(nodes: &[Node], seen: &mut HashSet<BlockId>, count: &mut u32) {
        for node in nodes {
            match node {
                Node::Label(block) => {
                    seen.insert(*block);
                }
                Node::Goto { target, .. } => *count += u32::from(seen.contains(target)),
                _ => {}
            }
            for list in lists(node) {
                walk(list, seen, count);
            }
        }
    }
    let mut count = 0;
    walk(nodes, &mut HashSet::new(), &mut count);
    count
}

/// The jumps into an `if`, loop or `switch` they do not stand in.
pub(super) fn inward(nodes: &[Node]) -> u32 {
    fn place(nodes: &[Node], own: usize, next: &mut usize, places: &mut HashMap<BlockId, usize>) {
        for node in nodes {
            if let Node::Label(block) = node {
                places.insert(*block, own);
            }
            for list in lists(node) {
                *next += 1;
                place(list, *next, next, places);
            }
        }
    }
    fn walk(
        nodes: &[Node],
        open: &mut Vec<usize>,
        next: &mut usize,
        places: &HashMap<BlockId, usize>,
    ) -> u32 {
        let mut count = 0;
        for node in nodes {
            if let Node::Goto { target, .. } = node {
                count += u32::from(places.get(target).is_some_and(|at| !open.contains(at)));
            }
            for list in lists(node) {
                *next += 1;
                open.push(*next);
                count += walk(list, open, next, places);
                open.pop();
            }
        }
        count
    }
    let mut places = HashMap::new();
    place(nodes, 0, &mut 0, &mut places);
    walk(nodes, &mut vec![0], &mut 0, &places)
}

/// How many `goto`s a tree holds.
pub(super) fn gotos(nodes: &[Node]) -> u32 {
    nodes
        .iter()
        .map(|node| {
            u32::from(matches!(node, Node::Goto { .. }))
                + lists(node).into_iter().map(gotos).sum::<u32>()
        })
        .sum()
}

/// How many `if`s of a tree hold their code where the branch is not taken.
pub(super) fn negations(nodes: &[Node]) -> u32 {
    nodes
        .iter()
        .map(|node| {
            u32::from(matches!(node, Node::If { cond, .. } if cond.negate))
                + lists(node).into_iter().map(negations).sum::<u32>()
        })
        .sum()
}

/// Whether a node prints nothing: a label no jump names, a memory join.
pub(super) fn quiet(node: &Node, used: &[bool]) -> bool {
    match node {
        Node::Label(block) => !used.get(*block as usize).copied().unwrap_or(true),
        Node::Stmt(Stmt::MemJoin { .. }) => true,
        _ => false,
    }
}

/// Leave out what prints nothing right behind a jump: nothing runs it.
fn prune(list: &mut Vec<Node>, used: &[bool], kept: &[bool]) {
    let mut gone = false;
    list.retain(|node| {
        let named = matches!(node, Node::Label(block)
            if kept.get(*block as usize).copied().unwrap_or(true));
        gone = match node {
            Node::Goto { .. } | Node::Break { .. } | Node::Continue { .. } | Node::Exit { .. } => {
                true
            }
            node => gone && !named && quiet(node, used),
        };
        !gone || !quiet(node, used)
    });
    for node in list {
        for_each_list(node, |_, inner| prune(inner, used, kept));
    }
}

/// The labels a list starts with, those jumps name first.
fn heads(nodes: &[Node], used: &[bool]) -> Vec<BlockId> {
    let mut heads: Vec<BlockId> = nodes
        .iter()
        .take_while(|node| matches!(node, Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. })))
        .filter_map(|node| match node {
            Node::Label(block) => Some(*block),
            _ => None,
        })
        .collect();
    heads.sort_by_key(|&head| !used.get(head as usize).copied().unwrap_or(false));
    heads
}

/// `if (c) { T } R` with a jump from `R` into `T`, where neither runs off
/// its end: `T` goes behind `R`.
fn tails_out(list: &mut Vec<Node>, used: &[bool], depth: usize) -> bool {
    if depth > MAX_FOLD_DEPTH {
        return false;
    }
    if leaves(list) {
        for at in (0..list.len()).rev() {
            let Node::If { then_, else_, .. } = &list[at] else {
                continue;
            };
            // The arm that goes, and what then runs instead of it.
            let rest = &list[at + 1..];
            // Jumps from outside alone, before a short rest: no jump then
            // goes into the `if`, and the test needs none.
            let entered = |arm: &[Node], other: &[Node]| {
                heads(arm, used)
                    .first()
                    .is_some_and(|&head| used.get(head as usize).copied().unwrap_or(false))
                    && !reaches(arm, arm)
                    && cost(other) + cost(rest) <= MAX_JUMPED
            };
            let out = |arm: &[Node], other: &[Node]| {
                leaves(arm)
                    && !lands(arm)
                    && (reaches(other, arm) || reaches(rest, arm) || entered(arm, other))
                    && (if shown(rest) {
                        leaves(rest)
                    } else {
                        leaves(other)
                    })
            };
            let in_then = out(then_, else_);
            if !in_then && !out(else_, then_) {
                continue;
            }
            let mut rest: Vec<Node> = list.drain(at + 1..).collect();
            let Some(Node::If {
                block,
                mut cond,
                then_,
                else_,
            }) = list.pop()
            else {
                unreachable!("an `if` stands here");
            };
            let (tail, mut other) = if in_then {
                (then_, else_)
            } else {
                (else_, then_)
            };
            other.append(&mut rest);
            cond.negate ^= in_then;
            let starts = heads(&tail, used);
            let start = starts.first().copied().filter(|_| reaches(&other, &tail));
            // The jump at the end of the rest is what running on does.
            let runs_on = matches!(
                other.last(),
                Some(Node::Goto { target, .. }) if starts.contains(target)
            );
            match start {
                Some(target) if !runs_on => {
                    cond.negate ^= true;
                    list.push(Node::If {
                        block,
                        cond,
                        then_: vec![Node::Goto { block, target }],
                        else_: Vec::new(),
                    });
                    list.extend(other);
                }
                _ => {
                    if runs_on {
                        other.pop();
                    }
                    if let Some(target) = start
                        && !shown(&other)
                    {
                        // Both ways run the tail: the test alone is left.
                        list.push(Node::If {
                            block,
                            cond,
                            then_: vec![Node::Goto { block, target }],
                            else_: Vec::new(),
                        });
                        list.extend(other);
                    } else {
                        list.push(Node::If {
                            block,
                            cond,
                            then_: other,
                            else_: Vec::new(),
                        });
                    }
                }
            }
            list.extend(tail);
            return true;
        }
    }
    let mut moved = false;
    for node in list {
        for_each_list(node, |_, inner| {
            moved = moved || tails_out(inner, used, depth + 1);
        });
    }
    moved
}

/// Printed lines `jump_over` nests one level deeper at most.
const MAX_JUMPED: u32 = 12;

/// `if (c) goto L; S; goto L;` is `if (!c) { S } goto L;`.
fn jump_over(list: &mut Vec<Node>, used: &[bool], depth: usize) -> bool {
    if depth > MAX_FOLD_DEPTH {
        return false;
    }
    if let Some((Node::Goto { target, .. }, before)) = list.split_last() {
        let target = *target;
        let test = before.iter().rposition(|node| {
            matches!(node, Node::If { then_, else_, .. }
                if !shown(else_) && lone_jump(then_, target, used) || !shown(then_) && lone_jump(else_, target, used))
        });
        if let Some(at) = test
            && shown(&before[at + 1..])
            && cost(&before[at + 1..]) <= MAX_JUMPED
            && !before[at + 1..]
                .iter()
                .any(|node| matches!(node, Node::Label(_)) && !quiet(node, used))
        {
            let last = list.len() - 1;
            let skipped: Vec<Node> = list.drain(at + 1..last).collect();
            let Node::If {
                cond, then_, else_, ..
            } = &mut list[at]
            else {
                unreachable!("an `if` stands here");
            };
            if shown(then_) {
                std::mem::swap(then_, else_);
                cond.negate = !cond.negate;
            }
            // The arm of the jump keeps what prints nothing.
            else_.retain(|node| !matches!(node, Node::Goto { .. }));
            then_.extend(skipped);
            return true;
        }
    }
    let mut moved = false;
    for node in list {
        for_each_list(node, |_, inner| {
            moved = moved || jump_over(inner, used, depth + 1);
        });
    }
    moved
}

/// Both arms of an `if` that end in one jump end before it, and the jump
/// follows the `if`.
fn common_jump(list: &mut Vec<Node>, used: &[bool], depth: usize) -> bool {
    if depth > MAX_FOLD_DEPTH {
        return false;
    }
    for at in 0..list.len() {
        let Node::If {
            cond, then_, else_, ..
        } = &mut list[at]
        else {
            continue;
        };
        let (Some(Node::Goto { target, .. }), Some(Node::Goto { target: other, .. })) =
            (then_.last(), else_.last())
        else {
            continue;
        };
        let empty = |arm: &[Node]| arm[..arm.len() - 1].iter().all(|node| quiet(node, used));
        if target != other || empty(then_) && empty(else_) {
            continue;
        }
        then_.pop();
        let jump = else_.pop().expect("the arm ends in a jump");
        if then_.iter().all(|node| quiet(node, used)) {
            std::mem::swap(then_, else_);
            cond.negate = !cond.negate;
        }
        list.insert(at + 1, jump);
        return true;
    }
    let mut moved = false;
    for node in list {
        for_each_list(node, |_, inner| {
            moved = moved || common_jump(inner, used, depth + 1);
        });
    }
    moved
}

/// Whether a list is `goto label;` and nothing else.
fn lone_jump(list: &[Node], label: BlockId, used: &[bool]) -> bool {
    let mut shown = list.iter().filter(|node| !quiet(node, used));
    matches!((shown.next(), shown.next()), (Some(Node::Goto { target, .. }), None) if *target == label)
}

/// Printed lines an island may have that goes into a loop it was not in.
const MAX_INTO_LOOP: u32 = 6;

/// An island only one jump reaches goes where the jump is.
fn inline_island(nodes: &mut Vec<Node>, label_used: &[bool]) -> bool {
    let mut targets = Vec::new();
    names(nodes, &mut Vec::new(), &mut targets);
    let mut found = None;
    every_list(nodes, &mut Vec::new(), &mut |path, list| {
        if found.is_some() {
            return;
        }
        for (start, end) in islands(list) {
            let island = &list[start..end];
            let (mut labels, mut own) = (Vec::new(), Vec::new());
            names(island, &mut labels, &mut own);
            let Some(&label) = heads(island, label_used).first() else {
                continue;
            };
            let entered = targets
                .iter()
                .filter(|target| labels.contains(target))
                .count();
            let within = own.iter().filter(|target| labels.contains(target)).count();
            if entered != within + 1
                || own.contains(&label)
                || !targets.contains(&label)
                || escapes(island, true, true)
            {
                continue;
            }
            let Some((to, at)) = find_goto(nodes, &mut Vec::new(), label) else {
                continue;
            };
            let steps = loop_steps(nodes, &to);
            if path.len() < steps && cost(island) > MAX_INTO_LOOP
                || path.get(..steps) != to.get(..steps) && cost(island) > MAX_INTO_LOOP
            {
                continue;
            }
            found = Some((path.clone(), start, end, to, at));
            return;
        }
    });
    let Some((path, start, end, mut to, mut at)) = found else {
        return false;
    };
    let island: Vec<Node> = list_at_mut(nodes, &path).drain(start..end).collect();
    moved_up(&path, end, end - start, &mut to, &mut at);
    list_at_mut(nodes, &to).splice(at..=at, island);
    true
}

/// A place behind `end` in the list `path` leads to moves up by `count`
/// nodes.
fn moved_up(path: &Path, end: usize, count: usize, to: &mut Path, at: &mut usize) {
    let steps = path.len();
    if to.len() >= steps && to[..steps] == path[..] {
        match to.get_mut(steps) {
            Some((index, _)) if *index >= end => *index -= count,
            None if *at >= end => *at -= count,
            _ => {}
        }
    }
}

/// The islands of a list: where each starts and ends.
fn islands(list: &[Node]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut start = 0;
    for end in 1..=list.len() {
        // Not in the middle of the labels or joins behind a jump.
        if !leaves(&list[end - 1..end]) {
            continue;
        }
        if start > 0 && !lands(&list[start..end]) {
            found.push((start, end));
        }
        start = end;
    }
    found
}

/// Islands in a row moved together at most.
const MAX_ROW: usize = 6;

/// The islands and the rows of them, each longest first.
fn runs(islands: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    for first in 0..islands.len() {
        let mut last = first;
        while last + 1 < islands.len()
            && last + 1 - first < MAX_ROW
            && islands[last].1 == islands[last + 1].0
        {
            last += 1;
        }
        for last in (first..=last).rev() {
            found.push((islands[first].0, islands[last].1));
        }
    }
    found
}

/// Where `label` stands.
fn find_label(list: &[Node], path: &mut Path, label: BlockId) -> Option<(Path, usize)> {
    if path.len() > MAX_FOLD_DEPTH {
        return None;
    }
    for (index, node) in list.iter().enumerate() {
        if matches!(node, Node::Label(block) if *block == label) {
            return Some((path.clone(), index));
        }
        for (slot, inner) in lists(node).into_iter().enumerate() {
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

/// How much of `path` leads into the innermost loop that holds its end.
fn loop_steps(nodes: &[Node], path: &[(usize, usize)]) -> usize {
    let mut steps = 0;
    for at in 0..path.len() {
        let node = &list_at(nodes, &path[..at])[path[at].0];
        if matches!(
            node,
            Node::While { .. } | Node::DoWhile { .. } | Node::Loop { .. }
        ) {
            steps = at + 1;
        }
    }
    steps
}

/// An island that ends in a jump to a label nothing falls into goes in
/// front of that label.
fn join_island(nodes: &mut Vec<Node>) -> bool {
    let mut found = None;
    every_list(nodes, &mut Vec::new(), &mut |path, list| {
        if found.is_some() {
            return;
        }
        for (start, end) in runs(&islands(list)) {
            let Node::Goto { target, .. } = list[end - 1] else {
                continue;
            };
            if escapes(&list[start..end], true, true) {
                continue;
            }
            let Some((to, at)) = find_label(nodes, &mut Vec::new(), target) else {
                continue;
            };
            // Not into itself, and only where nothing runs into the label.
            let own = to.len() >= path.len() && to[..path.len()] == *path && {
                let index = to.get(path.len()).map_or(at, |step| step.0);
                (start..end).contains(&index)
            };
            let before = &list_at(nodes, &to)[..at];
            if own || at == 0 || !leaves(before) || (to == *path && at == end) {
                continue;
            }
            // Every jump to the island comes from the loop it goes into.
            let steps = loop_steps(nodes, &to);
            if steps > 0 {
                let (mut labels, mut own, mut near, mut all) =
                    (Vec::new(), Vec::new(), Vec::new(), Vec::new());
                names(&list[start..end], &mut labels, &mut own);
                names(list_at(nodes, &to[..steps]), &mut Vec::new(), &mut near);
                names(nodes, &mut Vec::new(), &mut all);
                let count = |targets: &[BlockId]| {
                    targets
                        .iter()
                        .filter(|target| labels.contains(target))
                        .count()
                };
                let inside = path.len() >= steps && path[..steps] == to[..steps];
                if count(&near) + if inside { 0 } else { count(&own) } != count(&all) {
                    continue;
                }
            }
            found = Some((path.clone(), start, end, to, at));
            return;
        }
    });
    let Some((path, start, end, mut to, mut at)) = found else {
        return false;
    };
    let mut island: Vec<Node> = list_at_mut(nodes, &path).drain(start..end).collect();
    island.pop();
    moved_up(&path, end, end - start, &mut to, &mut at);
    list_at_mut(nodes, &to).splice(at..at, island);
    true
}

fn every_list(nodes: &[Node], path: &mut Path, visit: &mut impl FnMut(&Path, &[Node])) {
    if path.len() > MAX_FOLD_DEPTH {
        return;
    }
    visit(path, nodes);
    for (index, node) in nodes.iter().enumerate() {
        for (slot, inner) in lists(node).into_iter().enumerate() {
            path.push((index, slot));
            every_list(inner, path, visit);
            path.pop();
        }
    }
}

/// An island jumped to from behind goes to the end of its list, where that
/// leaves fewer jumps that go up the text.
fn sink_island(list: &mut Vec<Node>, label_used: &[bool], depth: usize) -> bool {
    if depth > MAX_FOLD_DEPTH {
        return false;
    }
    if leaves(list) {
        for (start, end) in islands(list) {
            if end == list.len()
                || !shown(&list[end..])
                || !names_labels(&list[start..end], label_used)
                || !reaches(&list[end..], &list[start..end])
            {
                continue;
            }
            let mut order = list.clone();
            let island: Vec<Node> = order.drain(start..end).collect();
            order.extend(island);
            if backward(&order) < backward(list) {
                *list = order;
                return true;
            }
        }
    }
    let mut moved = false;
    for node in list {
        for_each_list(node, |_, inner| {
            moved = moved || sink_island(inner, label_used, depth + 1);
        });
    }
    moved
}

/// `X; L: T; R` where neither `T` nor `R` runs off its end and `R` jumps to
/// `L` is `X; goto L; R; L: T`.
fn sink_tail(list: &mut Vec<Node>, depth: usize) -> bool {
    if depth > MAX_FOLD_DEPTH {
        return false;
    }
    if leaves(list) {
        for at in (1..list.len()).rev() {
            let Node::Label(label) = list[at] else {
                continue;
            };
            let Some(end) = (at + 1..list.len()).find(|&end| leaves(&list[at..end])) else {
                continue;
            };
            let (own, behind) = (&list[at..end], &list[end..]);
            let mut targets = Vec::new();
            names(behind, &mut Vec::new(), &mut targets);
            if !targets.contains(&label)
                || lands(own)
                || leaves(&list[..at])
                || !shown(&list[..at])
                || reaches(own, behind)
            {
                continue;
            }
            let mut tail: Vec<Node> = list.drain(at..end).collect();
            let block = from_block(&list[..at]).unwrap_or(label);
            list.insert(
                at,
                Node::Goto {
                    block,
                    target: label,
                },
            );
            if matches!(list.last(), Some(Node::Goto { target, .. }) if *target == label) {
                list.pop();
            }
            list.append(&mut tail);
            return true;
        }
    }
    let mut moved = false;
    for node in list {
        for_each_list(node, |_, inner| {
            moved = moved || sink_tail(inner, depth + 1);
        });
    }
    moved
}

/// The block the end of a list belongs to, as far as its nodes tell.
fn from_block(list: &[Node]) -> Option<BlockId> {
    list.iter().rev().find_map(|node| match node {
        Node::Label(block) | Node::If { block, .. } | Node::Switch { block, .. } => Some(*block),
        Node::While { header, .. } | Node::Loop { header, .. } => Some(*header),
        Node::DoWhile { latch, .. } => Some(*latch),
        _ => None,
    })
}

/// Every `if` whose `else` jumps into its `then`, and not the other way,
/// has its arms exchanged where that prints no more lines: `if (c) { A; L:
/// T } else { B; if (d) goto L; C }`.
pub(super) fn arms_swapped(list: &mut [Node], used: &[bool], lines: &Lines, depth: usize) -> bool {
    if depth > MAX_FOLD_DEPTH {
        return false;
    }
    let mut changed = false;
    for node in list {
        if matches!(node, Node::If { then_, else_, .. }
            if !else_.is_empty() && reaches(else_, then_) && !reaches(then_, else_))
        {
            let before = text_cost(std::slice::from_ref(node), used, lines);
            swap(node);
            if text_cost(std::slice::from_ref(node), used, lines) > before {
                swap(node);
            } else {
                changed = true;
            }
        }
        for_each_list(node, |_, inner| {
            changed |= arms_swapped(inner, used, lines, depth + 1)
        });
    }
    changed
}

fn swap(node: &mut Node) {
    if let Node::If {
        cond, then_, else_, ..
    } = node
    {
        std::mem::swap(then_, else_);
        cond.negate = !cond.negate;
    }
}

/// The tests the branch that leads to them has settled: by block, the
/// tested value and whether it holds. A block one outcome of a branch leads
/// to, and nothing else does, runs only after that outcome, and so does all
/// it dominates; the value is the same one there.
pub(super) fn settled(function: &Function, dom: &DomTree) -> Vec<Option<(ValueId, bool)>> {
    let mut found = vec![None; function.blocks.len()];
    for (index, block) in function.blocks.iter().enumerate() {
        let Terminator::Branch { cond, .. } = block.term else {
            continue;
        };
        let mut below = index as BlockId;
        for _ in 0..MAX_DOMINATORS {
            let above = dom.idom[below as usize];
            if above == NONE || above == below {
                break;
            }
            if let Terminator::Branch {
                cond: tested,
                then_,
                else_,
            } = function.blocks[above as usize].term
                && tested == cond
                && then_ != else_
                && (below == then_ || below == else_)
                && function.blocks[below as usize].preds == [above]
            {
                found[index] = Some((cond, below == then_));
                break;
            }
            below = above;
        }
    }
    found
}

/// Leave out the tests `settled` lists, where no jump goes into the arm
/// that never runs. Returns the `goto`s that went.
pub(super) fn undecided(
    nodes: &mut Vec<Node>,
    settled: &[Option<(ValueId, bool)>],
    label_used: &[bool],
) -> u32 {
    let before = gotos(nodes);
    let mut dropped = false;
    drop_settled(nodes, settled, label_used, 0, &mut dropped);
    if !dropped {
        return 0;
    }
    before - gotos(nodes)
}

fn drop_settled(
    list: &mut Vec<Node>,
    settled: &[Option<(ValueId, bool)>],
    label_used: &[bool],
    depth: usize,
    dropped: &mut bool,
) {
    if depth > 2 * MAX_FOLD_DEPTH {
        return;
    }
    let mut index = 0;
    while index < list.len() {
        if let Node::If {
            block,
            cond,
            then_,
            else_,
        } = &mut list[index]
            && let Some(Some((value, holds))) = settled.get(*block as usize)
            && *value == cond.value
        {
            let (runs, never) = if *holds != cond.negate {
                (then_, else_)
            } else {
                (else_, then_)
            };
            if !names_labels(never, label_used) && !lands(never) {
                let runs = std::mem::take(runs);
                list.splice(index..=index, runs);
                *dropped = true;
                continue;
            }
        }
        for_each_list(&mut list[index], |_, inner| {
            drop_settled(inner, settled, label_used, depth + 1, dropped)
        });
        index += 1;
    }
}

/// Labels no jump names any more, and no indirect jump may reach, are no
/// longer named.
pub(super) fn unname(nodes: &mut [Node], label_used: &mut [bool], kept: &[bool]) {
    let mut count = vec![0u32; label_used.len()];
    count_gotos(nodes, &mut count);
    for (block, used) in label_used.iter_mut().enumerate() {
        if count[block] == 0 && !kept.get(block).copied().unwrap_or(true) {
            *used = false;
        }
    }
}
