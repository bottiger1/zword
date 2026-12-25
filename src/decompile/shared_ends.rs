//! A tail several arms end in, written once after them (the
//! readable-structure layer).
//!
//! The layout copies a short tail that ends the function, a tail call say,
//! to every place that reaches it:
//!
//! ```c
//! if (a) { T } R; switch (x) { case 1: A; T case 2: B; T default: T }
//! ```
//!
//! Each copy is the same blocks, run from the same state as the jump it
//! stands for. Where dropping a copy lets control run on to the end of the
//! list, one `T` there serves all of them:
//!
//! ```c
//! if (!a) { R; switch (x) { case 1: A; break; case 2: B; break; } } T
//! ```
//!
//! with no `goto`. A copy is dropped only
//!
//! * at the end of the list, of an arm of the `if` the list ends in, or of a
//!   `case` of the `switch` it ends in, whose body then ends in `break`;
//! * at the end of an arm that never runs on, of an `if` further up: what
//!   follows the `if` goes into its other arm, which alone reached it;
//!
//! * the same where several `if`s are one test in the text, `a && b`, and
//!   what follows still prints once.
//!
//! So every path runs the statements it ran, in the same order. In the body
//! of a loop the same goes for tails that end in its `break` or `continue`;
//! they never leave the body, nor a `switch` whose own `break` that would
//! become. A copy a jump leads into stays. The caller compares the texts.

use std::cell::Cell;
use std::collections::HashMap;

use super::block_order::{MAX_NODES, lists, quiet, size};
use super::emit::{Node, Stmt};
use super::hir::{BlockId, Function, Terminator};
use super::structure_merge::{
    Lines, MAX_FOLD_DEPTH, for_each_list, lands, lone_if, names_labels, same_code, share_arm_ends,
    text_cost,
};

/// Statements of a tail looked for.
const MAX_TAIL: usize = 6;
/// Tails tried on one list.
const MAX_TAILS: usize = 12;
/// Ends of lists looked at, about.
const MAX_ENDS: usize = 512;
/// Lines that go one level in for each copy that goes with them, as many as
/// the copy has at least, and at most.
const MOVED_PER_COPY: u32 = 8;
const MAX_MOVED: u32 = 60;

/// Rounds of sharing tails and the ends of arms, each of which may leave
/// more for the other.
const MAX_ROUNDS: usize = 4;

/// Lines of tests that one `if` may print for, and how often they are looked
/// at in one tree: each time copies what follows them.
const MAX_TEST: u32 = 6;
const MAX_TESTS: u32 = 24;

/// What the sharing of one tree reads.
pub(super) struct Ends<'a> {
    pub(super) function: &'a Function,
    pub(super) used: &'a [bool],
    pub(super) lines: &'a Lines<'a>,
    /// Tests looked at by [`Self::one_test`].
    pub(super) tests: Cell<u32>,
    /// Copies gone from what follows such a test, which goes with those of
    /// the test.
    pub(super) gone: Cell<u32>,
}

impl Ends<'_> {
    /// Write the tails of `nodes` once where that reads better; returns the
    /// copies gone.
    pub(super) fn shared(&self, nodes: &mut Vec<Node>) -> u32 {
        if size(nodes) > MAX_NODES {
            return 0;
        }
        let mut other = nodes.clone();
        let mut gone = self.within(nodes, 0);
        // Where a copy leaves in each arm of an `if` and another one behind
        // it, the two are one tail only once both read alike.
        if self.jumps_behind(&mut other, 0) {
            let mut behind = 0;
            for _ in 0..MAX_ROUNDS {
                let joined = share_arm_ends(&mut other, self.used, 0);
                if joined {
                    turned(&mut other, self.used);
                }
                let gone = self.within(&mut other, 0);
                behind += gone + u32::from(joined);
                if gone == 0 {
                    break;
                }
            }
            let cost = |nodes: &[Node]| text_cost(nodes, self.used, self.lines);
            if cost(&other) < cost(nodes) {
                *nodes = other;
                gone = behind.max(1);
            }
        }
        if gone > 0 {
            self.without_empty_defaults(nodes);
        }
        gone
    }

    /// Put the way out both arms of an `if` end in behind it:
    /// `if (a) { X; break; } else { Y; break; }` is `if (a) { X; } else {
    /// Y; } break;`, and so is the same with `Y; break;` behind the `if`.
    fn jumps_behind(&self, list: &mut Vec<Node>, depth: usize) -> bool {
        if depth > MAX_FOLD_DEPTH {
            return false;
        }
        let mut changed = false;
        for node in list.iter_mut() {
            for_each_list(node, |_, inner| {
                changed |= self.jumps_behind(inner, depth + 1);
            });
        }
        let mut index = list.len();
        while index > 0 {
            index -= 1;
            let Some(way) = list.last().and_then(Leaves::of) else {
                // Both arms leave alike.
                if index + 1 == list.len()
                    && let Node::If { then_, else_, .. } = &mut list[index]
                    && let Some(way) = then_.last().and_then(Leaves::of)
                    && else_.last().and_then(Leaves::of) == Some(way)
                    && let Some(jump) = then_.pop()
                {
                    else_.pop();
                    list.push(jump);
                    changed = true;
                }
                break;
            };
            let end = list.len() - 1;
            if index == end {
                continue;
            }
            let rest = &list[index + 1..end];
            let Node::If { then_, else_, .. } = &list[index] else {
                continue;
            };
            let leaves = |arm: &[Node]| arm.last().and_then(Leaves::of) == Some(way);
            let other = match (leaves(then_), leaves(else_)) {
                (true, false) if !self.ends(else_) => 1,
                (false, true) if !self.ends(then_) => 0,
                _ => continue,
            };
            if names_labels(rest, self.used) || lands(rest) {
                continue;
            }
            let jump = list.pop();
            let rest = list.split_off(index + 1);
            if let Node::If { then_, else_, .. } = &mut list[index] {
                let (stays, takes) = if other == 1 {
                    (then_, else_)
                } else {
                    (else_, then_)
                };
                stays.pop();
                takes.extend(rest);
            }
            list.extend(jump);
            changed = true;
        }
        changed
    }

    /// Leave out each `default` that only leaves its `switch`: a value no
    /// case lists goes on behind it.
    fn without_empty_defaults(&self, nodes: &mut [Node]) {
        for node in nodes {
            if let Node::Switch { default, .. } = node
                && default.as_ref().is_some_and(|body| {
                    body.iter()
                        .all(|node| quiet(node, self.used) || matches!(node, Node::Break { .. }))
                })
            {
                *default = None;
            }
            for_each_list(node, |_, inner| self.without_empty_defaults(inner));
        }
    }

    fn within(&self, list: &mut Vec<Node>, depth: usize) -> u32 {
        if depth > MAX_FOLD_DEPTH {
            return 0;
        }
        let mut gone = 0;
        loop {
            match self.one(list) {
                0 => break,
                copies => gone += copies,
            }
        }
        for node in list.iter_mut() {
            for_each_list(node, |_, inner| gone += self.within(inner, depth + 1));
        }
        gone
    }

    /// Share the tail of `list` that saves the most: lines, and copies of a
    /// tail, which are one line each at least. Returns the copies gone.
    fn one(&self, list: &mut Vec<Node>) -> u32 {
        if !self.ends(list) {
            return 0;
        }
        let mut exits = HashMap::new();
        count_exits(list, false, &mut exits);
        exits.retain(|_, count| *count > 1);
        if exits.is_empty() {
            return 0;
        }
        let mut found = Vec::new();
        self.tails(list, &exits, false, 0, &mut found);
        let before = i64::from(text_cost(list, self.used, self.lines));
        let mut best: Option<(i64, u32, Vec<Node>)> = None;
        let mut tried: Vec<&[Node]> = Vec::new();
        for (index, &tail) in found.iter().enumerate() {
            if tried.len() >= MAX_TAILS {
                break;
            }
            if tried.iter().any(|other| same_tail(other, tail))
                || !found[index + 1..]
                    .iter()
                    .any(|other| same_tail(other, tail))
            {
                continue;
            }
            tried.push(tail);
            let mut shared = list.clone();
            let gone = self.strip(&mut shared, tail, 0).saturating_sub(1);
            if gone == 0 {
                continue;
            }
            shared.extend_from_slice(tail);
            let after = i64::from(text_cost(&shared, self.used, self.lines));
            let saved = before - after + i64::from(gone);
            if saved > 0 && best.as_ref().is_none_or(|(most, ..)| saved > *most) {
                best = Some((saved, gone, shared));
            }
        }
        let Some((_, gone, shared)) = best else {
            return 0;
        };
        *list = shared;
        gone
    }

    /// The tails worth sharing at the ends of `list` and the lists in it
    /// that no loop holds, longest first at each end.
    fn tails<'t>(
        &self,
        list: &'t [Node],
        exits: &HashMap<Leaves, u32>,
        in_switch: bool,
        depth: usize,
        found: &mut Vec<&'t [Node]>,
    ) {
        if depth > MAX_FOLD_DEPTH || found.len() > MAX_ENDS {
            return;
        }
        let last = list.iter().rposition(|node| !quiet(node, self.used));
        if let Some(last) = last
            && let Some(way) = Leaves::of(&list[last])
            && exits.contains_key(&way)
            && !(in_switch && matches!(way, Leaves::Break))
        {
            let mut at = last;
            let mut own = Vec::new();
            loop {
                let tail = &list[at..=last];
                if names_labels(tail, self.used) || lands(tail) || holds_jump(&list[at..last]) {
                    break;
                }
                if self.worth(tail, way) {
                    own.push(tail);
                }
                let shown = |node: &Node| !matches!(node, Node::Label(_)) && !quiet(node, &[]);
                match list[..at].iter().rposition(shown) {
                    Some(before) if own.len() < MAX_TAIL && last - before <= 4 * MAX_TAIL => {
                        at = before
                    }
                    _ => break,
                }
            }
            found.extend(own.into_iter().rev());
        }
        for node in list {
            if matches!(node, Node::If { .. } | Node::Switch { .. }) {
                let in_switch = in_switch || matches!(node, Node::Switch { .. });
                for inner in lists(node) {
                    self.tails(inner, exits, in_switch, depth + 1, found);
                }
            }
        }
    }

    /// Whether a tail is more than a `return` of a value.
    fn worth(&self, tail: &[Node], way: Leaves) -> bool {
        text_cost(tail, self.used, self.lines) > 1
            || matches!(way, Leaves::Exit(exit) if !matches!(
                self.function.blocks[exit as usize].term,
                Terminator::Return { .. }
            ))
            || tail.iter().any(|node| {
                matches!(node, Node::Stmt(Stmt::Effect { value, .. })
                    if !(self.lines.silent)(*value))
            })
    }

    /// Drop the copies of `tail` after which control runs off the end of
    /// `list`, where the tail then follows; returns how many. Running off
    /// that end must lead to the tail already, or never happen.
    fn strip(&self, list: &mut Vec<Node>, tail: &[Node], depth: usize) -> u32 {
        if depth > MAX_FOLD_DEPTH {
            return 0;
        }
        if let Some(at) = self.copy(list, tail, depth) {
            list.truncate(at);
            // What stands before a copy at the end of a list ends there too.
            return 1 + self.strip(list, tail, depth + 1);
        }
        let mut index = 0;
        while index < list.len() {
            let last = list[index + 1..].iter().all(|node| quiet(node, self.used));
            match &mut list[index] {
                Node::If { .. } if last => return self.arms(&mut list[index], tail, depth),
                // A `break` in it would be its own.
                Node::Switch { .. } if last && !breaks(tail) => {
                    return self.cases(&mut list[index], tail, depth);
                }
                Node::If { .. } => {
                    if let Some(dropped) = self.further_up(list, index, tail, depth) {
                        return dropped;
                    }
                }
                _ => {}
            }
            index += 1;
        }
        0
    }

    /// Where `list` ends in a copy of `tail`. (A label needs a statement
    /// behind it, which only the end of the whole list gets back.)
    fn copy(&self, list: &[Node], tail: &[Node], depth: usize) -> Option<usize> {
        let size = tail.len();
        let least = list.len().saturating_sub(2 * size + 2 * MAX_TAIL);
        (least..list.len())
            .rev()
            .filter(|&at| !matches!(list[at], Node::Label(_)) && !quiet(&list[at], &[]))
            .find(|&at| same_tail(&list[at..], tail))
            .filter(|&at| !names_labels(&list[at..], self.used) && !lands(&list[at..]))
            .filter(|&at| {
                depth == 0
                    || !list[..at]
                        .iter()
                        .rev()
                        .take_while(|node| matches!(node, Node::Label(_)) || quiet(node, &[]))
                        .any(|node| !quiet(node, self.used))
            })
    }

    /// Lines that may go one level in where `copies` of `tail` go.
    fn most_moved(&self, copies: u32, tail: &[Node]) -> u32 {
        let lines = text_cost(tail, self.used, self.lines).max(MOVED_PER_COPY);
        (copies * lines).min(MAX_MOVED)
    }

    /// The `if` a list ends in.
    fn arms(&self, node: &mut Node, tail: &[Node], depth: usize) -> u32 {
        let Node::If {
            cond, then_, else_, ..
        } = node
        else {
            return 0;
        };
        let before = (then_.clone(), else_.clone());
        let dropped = self.strip(then_, tail, depth + 1) + self.strip(else_, tail, depth + 1);
        let empty = |arm: &[Node]| arm.iter().all(|node| quiet(node, self.used));
        match (empty(then_), empty(else_)) {
            // The test may read memory or call.
            (true, true) if dropped > 0 => {
                (*then_, *else_) = before;
                return 0;
            }
            (true, false) => {
                std::mem::swap(then_, else_);
                cond.negate = !cond.negate;
            }
            _ => {}
        }
        dropped
    }

    /// The `switch` a list ends in.
    fn cases(&self, node: &mut Node, tail: &[Node], depth: usize) -> u32 {
        let Node::Switch {
            block,
            cases,
            default,
            ..
        } = node
        else {
            return 0;
        };
        let mut dropped = 0;
        for case in cases.iter_mut() {
            // One that runs into the next does not end where the `switch`
            // does.
            if !self.ends(&case.body) {
                continue;
            }
            let mut body = case.body.clone();
            while body
                .last()
                .is_some_and(|node| quiet(node, self.used) || matches!(node, Node::Break { .. }))
            {
                body.pop();
            }
            let copies = self.strip(&mut body, tail, depth + 1);
            if copies > 0 {
                dropped += copies;
                body.push(Node::Break { block: *block });
                case.body = body;
            }
        }
        if let Some(body) = default {
            let copies = self.strip(body, tail, depth + 1);
            // Said until the end ([`without_empty_defaults`]): a `switch` with
            // no `default` is one whose cases list every value that occurs.
            if copies > 0 && body.iter().all(|node| quiet(node, self.used)) {
                body.push(Node::Break { block: *block });
            }
            dropped += copies;
        }
        dropped
    }

    /// An `if` with more behind it, an arm of which ends in the tail and
    /// never reaches what follows: that goes into the other arm.
    fn further_up(
        &self,
        list: &mut Vec<Node>,
        index: usize,
        tail: &[Node],
        depth: usize,
    ) -> Option<u32> {
        let Node::If { then_, else_, .. } = &list[index] else {
            return None;
        };
        let in_then = match (self.ends(then_), self.ends(else_)) {
            (true, false) => true,
            (false, true) => false,
            (false, false) => return self.one_test(list, index, tail, depth),
            (true, true) => return None,
        };
        let rest = &list[index + 1..];
        if names_labels(rest, self.used) || lands(rest) {
            return None;
        }
        let mut arm = if in_then { then_ } else { else_ }.clone();
        let mut dropped = self.strip(&mut arm, tail, depth + 1);
        if dropped == 0 {
            return None;
        }
        let mut rest = rest.to_vec();
        dropped += self.strip(&mut rest, tail, depth + 1);
        if text_cost(&rest, self.used, self.lines)
            > self.most_moved(dropped + self.gone.get(), tail)
        {
            return None;
        }
        list.truncate(index + 1);
        let Node::If {
            cond, then_, else_, ..
        } = &mut list[index]
        else {
            unreachable!("an `if` stands here");
        };
        if !in_then {
            std::mem::swap(then_, else_);
            cond.negate = !cond.negate;
        }
        *then_ = arm;
        else_.extend(rest);
        let empty = |arm: &[Node]| arm.iter().all(|node| quiet(node, self.used));
        if empty(then_) || lone_if(then_) && !lone_if(else_) {
            std::mem::swap(then_, else_);
            cond.negate = !cond.negate;
        }
        Some(dropped)
    }

    /// `if (a) { if (b) { T } } R`, one test `a && b` in the text: `R` goes
    /// into each arm that runs on, where the text prints it once for all of
    /// them (`joined_tests`).
    fn one_test(
        &self,
        list: &mut Vec<Node>,
        index: usize,
        tail: &[Node],
        depth: usize,
    ) -> Option<u32> {
        let (Node::If { then_, else_, .. }, Some(way)) =
            (&list[index], tail.last().and_then(Leaves::of))
        else {
            return None;
        };
        let rest = &list[index + 1..];
        if !(exits_by(then_, way) || exits_by(else_, way))
            || text_cost(&list[index..=index], self.used, self.lines) > MAX_TEST
            || self.tests.get() >= MAX_TESTS
            || names_labels(rest, self.used)
            || lands(rest)
        {
            return None;
        }
        self.tests.set(self.tests.get() + 1);
        let mut rest = rest.to_vec();
        let mut dropped = self.strip(&mut rest, tail, depth + 1);
        let mut test = list[index].clone();
        let Node::If { then_, else_, .. } = &mut test else {
            return None;
        };
        for arm in [then_, else_] {
            if !self.ends(arm) {
                arm.extend(rest.iter().cloned());
            }
        }
        let outer = self.gone.replace(self.gone.get() + dropped);
        let own = self.arms(&mut test, tail, depth + 1);
        self.gone.set(outer);
        dropped += own;
        let test = [test];
        let after = text_cost(&test, self.used, self.lines);
        if own == 0
            || after > self.most_moved(dropped, tail)
            || after
                >= text_cost(&list[index..=index], self.used, self.lines)
                    + text_cost(&rest, self.used, self.lines)
        {
            return None;
        }
        list.truncate(index);
        list.extend(test);
        Some(dropped)
    }

    /// Whether control never runs off the end of a list, a `break` or
    /// `continue` counted as leaving it.
    fn ends(&self, nodes: &[Node]) -> bool {
        let Some(last) = nodes.iter().rfind(|node| {
            !quiet(node, self.used) && !matches!(node, Node::Stmt(Stmt::HiddenSave { .. }))
        }) else {
            return false;
        };
        match last {
            Node::Exit { .. } | Node::Goto { .. } | Node::Break { .. } | Node::Continue { .. } => {
                true
            }
            Node::If { then_, else_, .. } => self.ends(then_) && self.ends(else_),
            Node::Loop { body, .. } => !breaks(body),
            Node::Once { body } => self.ends(body) && !breaks(body),
            Node::Switch {
                block,
                cases,
                default,
                ..
            } => {
                let last = match default {
                    Some(body) => Some(body),
                    // The rows of a jump table are every value that comes to
                    // it. One made of tests (`switch_chains`) says nothing of
                    // the other values.
                    None if matches!(
                        self.function.blocks[*block as usize].term,
                        Terminator::Switch { .. }
                    ) =>
                    {
                        cases.last().map(|case| &case.body)
                    }
                    None => None,
                };
                last.is_some_and(|body| self.ends(body))
                    && !cases.iter().any(|case| breaks(&case.body))
                    && !default.as_ref().is_some_and(|body| breaks(body))
            }
            _ => false,
        }
    }
}

/// `if (a) {} else { X }` as `if (!a) { X }`, everywhere.
fn turned(nodes: &mut [Node], used: &[bool]) {
    for node in nodes {
        for_each_list(node, |_, inner| turned(inner, used));
        if let Node::If {
            cond, then_, else_, ..
        } = node
            && then_.iter().all(|node| quiet(node, used))
            && !else_.iter().all(|node| quiet(node, used))
        {
            std::mem::swap(then_, else_);
            cond.negate = !cond.negate;
        }
    }
}

/// Whether two tails of one loop or `switch` run the same. The block a
/// `break` or `continue` leaves from only tells where it came from.
fn same_tail(a: &[Node], b: &[Node]) -> bool {
    match (a.split_last(), b.split_last()) {
        (Some((x, a)), Some((y, b))) => {
            let way = Leaves::of(x);
            way.is_some() && way == Leaves::of(y) && same_code(a, b)
        }
        _ => false,
    }
}

/// How a tail leaves: which exit it is, or the way out of the innermost
/// loop or `switch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Leaves {
    Exit(BlockId),
    Break,
    Continue,
}

impl Leaves {
    fn of(node: &Node) -> Option<Self> {
        match *node {
            Node::Exit { block } => Some(Self::Exit(block)),
            Node::Break { .. } => Some(Self::Break),
            Node::Continue { .. } => Some(Self::Continue),
            _ => None,
        }
    }
}

/// Whether a list leaves the way a tail does, loops aside.
fn exits_by(nodes: &[Node], way: Leaves) -> bool {
    nodes.iter().any(|node| match node {
        Node::Switch { .. } if matches!(way, Leaves::Break) => false,
        Node::If { .. } | Node::Switch { .. } => {
            lists(node).into_iter().any(|list| exits_by(list, way))
        }
        node => Leaves::of(node) == Some(way),
    })
}

/// Whether one exit stands more than once in a list, or one way out of a
/// loop in the loop's body.
pub(super) fn repeated(nodes: &[Node]) -> bool {
    let mut exits = HashMap::new();
    count_exits(nodes, false, &mut exits);
    exits.values().any(|&count| count > 1)
        || nodes
            .iter()
            .any(|node| lists(node).into_iter().any(repeated))
}

/// How often each way out stands in a list, loops aside. A `break` in a
/// `switch` is that of the `switch`.
fn count_exits(nodes: &[Node], in_switch: bool, exits: &mut HashMap<Leaves, u32>) {
    for node in nodes {
        match node {
            Node::If { .. } | Node::Switch { .. } => {
                let in_switch = in_switch || matches!(node, Node::Switch { .. });
                for list in lists(node) {
                    count_exits(list, in_switch, exits);
                }
            }
            node => {
                if let Some(way) = Leaves::of(node)
                    && !(in_switch && matches!(way, Leaves::Break))
                {
                    *exits.entry(way).or_default() += 1;
                }
            }
        }
    }
}

/// Whether a list holds a jump: a `goto`, or a `break` or `continue`, which
/// would belong to another construct elsewhere.
fn holds_jump(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| {
        matches!(
            node,
            Node::Goto { .. } | Node::Break { .. } | Node::Continue { .. }
        ) || lists(node).into_iter().any(holds_jump)
    })
}

/// Whether a list holds a `break` of the construct it is the body of.
fn breaks(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Break { .. } => true,
        Node::If { then_, else_, .. } => breaks(then_) || breaks(else_),
        _ => false,
    })
}

#[cfg(test)]
#[path = "shared_ends_tests.rs"]
mod tests;
