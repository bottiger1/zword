//! Tests joined by `&&` and `||`.
//!
//! The compiler turns `if (a || (b && c)) X else Y` into three branches to
//! two places. The layout prints each branch as an `if` of its own, with a
//! copy of `X` or `Y` wherever one is reached again. This module finds the
//! trees of `if`s that lead to two places only and gives the one test they
//! make, so that each place prints once.
//!
//! What runs does not change: the tests stand in the condition in the order
//! the tree runs them, C's `&&` and `||` skip the ones the tree skips, and
//! an arm left out is a copy of the one that prints, reached with the same
//! state (nothing stands between the test and either).

use super::emit::{Cond, Node, Stmt};
use super::hir::{BlockId, ValueId};

/// Conditions one `if` prints joined by `&&` and `||`.
const MAX_JOINED_TESTS: usize = 64;
/// Tests inside tests one step of `Arms::absorb` looks into, and the
/// `if`s it looks at in all.
const MAX_JOINED_DEPTH: usize = 8;
const MAX_JOINED_STEPS: usize = 256;
/// Conditions a test with a `?:` holds.
const MAX_CHOICE_TESTS: usize = 6;
/// `if`s looked at for one, besides those of `absorb`: a search in vain
/// must not end the joining of the tests around it.
const MAX_CHOICE_STEPS: usize = 32;

/// The test of an `if`: one condition, or several joined by `||` (`any`) or
/// `&&`, tested from left to right as far as C's operators go.
#[derive(Debug, Clone)]
pub(crate) enum Test {
    One {
        block: BlockId,
        cond: Cond,
        /// What runs just before the condition is tested, without printing
        /// or as a call printed in its place in the condition.
        pre: Vec<Stmt>,
    },
    Many {
        any: bool,
        parts: Vec<Test>,
    },
    /// `cond ? yes : no`: only one of the two is tested.
    Choice {
        cond: Box<Test>,
        yes: Box<Test>,
        no: Box<Test>,
    },
}

impl Test {
    /// The block whose branch is tested first.
    pub(crate) fn first_block(&self) -> BlockId {
        match self {
            Self::One { block, .. } => *block,
            Self::Many { parts, .. } => parts[0].first_block(),
            Self::Choice { cond, .. } => cond.first_block(),
        }
    }

    /// The conditions the test holds.
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::One { .. } => 1,
            Self::Many { parts, .. } => parts.iter().map(Self::len).sum(),
            Self::Choice { cond, yes, no } => cond.len() + yes.len() + no.len(),
        }
    }

    /// The test that holds exactly when this one does not; the same
    /// conditions are tested, in the same order.
    pub(crate) fn negated(self) -> Self {
        match self {
            Self::One { block, cond, pre } => Self::One {
                block,
                cond: Cond {
                    value: cond.value,
                    negate: !cond.negate,
                },
                pre,
            },
            Self::Many { any, parts } => Self::Many {
                any: !any,
                parts: parts.into_iter().map(Self::negated).collect(),
            },
            Self::Choice { cond, yes, no } => Self::Choice {
                cond,
                yes: Box::new(yes.negated()),
                no: Box::new(no.negated()),
            },
        }
    }

    /// `self || next`, or `self && next`.
    pub(crate) fn join(self, any: bool, next: Self) -> Self {
        let mut parts = Vec::new();
        for side in [self, next] {
            match side {
                Self::Many {
                    any: inner,
                    parts: more,
                } if inner == any => parts.extend(more),
                side => parts.push(side),
            }
        }
        Self::Many { any, parts }
    }

    /// Run `before` ahead of the first condition.
    pub(crate) fn after(mut self, before: Vec<Stmt>) -> Self {
        let mut at = &mut self;
        loop {
            match at {
                Self::One { pre, .. } => {
                    pre.splice(0..0, before);
                    return self;
                }
                Self::Many { parts, .. } => at = &mut parts[0],
                Self::Choice { cond, .. } => at = cond,
            }
        }
    }
}

/// An `if` with the tests that lead to the same two places taken into its
/// own test.
#[derive(Debug, Clone)]
pub(crate) struct Joined<'n> {
    pub(crate) test: Test,
    pub(crate) then_: &'n [Node],
    pub(crate) else_: &'n [Node],
    /// Copies of an arm that print no more, and what stands after a test
    /// taken in: their statements that print nothing run on no line.
    pub(crate) dropped: Vec<&'n [Node]>,
}

impl<'n> Joined<'n> {
    pub(crate) fn one(block: BlockId, cond: Cond, then_: &'n [Node], else_: &'n [Node]) -> Self {
        Self {
            test: Test::One {
                block,
                cond,
                pre: Vec::new(),
            },
            then_,
            else_,
            dropped: Vec::new(),
        }
    }
}

/// What the search asks of the text the tree prints as.
pub(crate) trait Arms {
    /// Whether some jump names the label.
    fn named(&self, label: BlockId) -> bool;

    /// Whether the statement prints nothing.
    fn silent(&self, statement: &Stmt) -> bool;

    /// Whether the statement is a call printed in the statement after it.
    fn folds(&self, statement: &Stmt) -> bool;

    /// Whether the statement can print in the condition behind it, where
    /// that reads what it assigns: `(v = *p) == 5`.
    fn rides(&self, _statement: &Stmt, _cond: &Cond) -> bool {
        false
    }

    /// Whether printing a list once instead of twice is worth a test with
    /// an assignment in it: it is more than one line, or a jump.
    fn worth(&self, nodes: &[Node]) -> bool {
        match self.shown(nodes)[..] {
            [] | [Node::Stmt(_) | Node::Exit { .. }] => false,
            [Node::Break { .. } | Node::Continue { .. }] => false,
            // `return value;`.
            [Node::Stmt(statement), Node::Exit { .. }] => {
                matches!(statement, Stmt::Effect { binds, .. } if binds.is_empty())
            }
            _ => true,
        }
    }

    /// Whether two operands print as the same text and mean the same.
    fn same_operand(&self, a: ValueId, b: ValueId) -> bool;

    /// The nodes of a list that print.
    fn shown<'n>(&self, nodes: &'n [Node]) -> Vec<&'n Node> {
        nodes.iter().filter(|node| self.shows(node)).collect()
    }

    fn shows(&self, node: &Node) -> bool {
        match node {
            Node::Label(block) => self.named(*block),
            Node::Stmt(statement) => !self.silent(statement),
            _ => true,
        }
    }

    /// Whether control never runs past the end of a node list.
    fn leaves(&self, nodes: &[Node]) -> bool {
        match nodes.iter().rfind(|node| self.shows(node)) {
            Some(
                Node::Exit { .. } | Node::Break { .. } | Node::Continue { .. } | Node::Goto { .. },
            ) => true,
            Some(Node::If { then_, else_, .. }) => self.leaves(then_) && self.leaves(else_),
            Some(Node::Loop { body, .. }) => !contains_break(body),
            Some(Node::Once { body }) => self.leaves(body) && !contains_break(body),
            _ => false,
        }
    }

    /// The first `if` of a list, when nothing before it prints a line: its
    /// index, what runs before its test, and whether that includes an
    /// assignment the test prints (only with `ride`).
    fn head(&self, nodes: &[Node], ride: bool) -> Option<(usize, Vec<Stmt>, bool)> {
        let mut before = Vec::new();
        let mut called = false;
        let mut rider = None;
        for (index, node) in nodes.iter().enumerate() {
            match node {
                Node::Label(label) if !self.named(*label) => {}
                Node::Stmt(statement) if self.silent(statement) => before.push(statement.clone()),
                Node::Stmt(statement) if self.folds(statement) => {
                    called = true;
                    before.push(statement.clone());
                }
                Node::Stmt(statement) if ride && rider.is_none() => {
                    rider = Some(statement);
                    before.push(statement.clone());
                }
                Node::If { cond, .. } => {
                    return rider
                        .is_none_or(|statement| !called && self.rides(statement, cond))
                        .then_some((index, before, rider.is_some()));
                }
                _ => return None,
            }
        }
        None
    }

    /// The one `if` a list prints as, when it is no more than that: what
    /// runs before its test, and what stands after it.
    fn lone_test<'n>(
        &self,
        nodes: &'n [Node],
        ride: bool,
    ) -> Option<(Vec<Stmt>, Joined<'n>, &'n [Node])> {
        let (index, before, _) = self.head(nodes, ride)?;
        let Node::If {
            block,
            cond,
            then_,
            else_,
        } = &nodes[index]
        else {
            return None;
        };
        let after = &nodes[index + 1..];
        (!after.iter().any(|node| self.shows(node))).then(|| {
            let test = Joined::one(*block, *cond, then_, else_);
            (before, test, after)
        })
    }

    /// `if (c) X; Y` where X never falls through and prints, as `if (c) X
    /// else Y`: `lone_test` for a list that ends in Y.
    fn guard<'n>(
        &self,
        nodes: &'n [Node],
        ride: bool,
    ) -> Option<(Vec<Stmt>, Joined<'n>, &'n [Node])> {
        let (index, before, _) = self.head(nodes, ride)?;
        let Node::If {
            block,
            cond,
            then_,
            else_,
        } = &nodes[index]
        else {
            return None;
        };
        let rest = &nodes[index + 1..];
        let guards = !else_.iter().any(|node| self.shows(node))
            && rest.iter().any(|node| self.shows(node))
            && self.leaves(then_);
        guards.then(|| (before, Joined::one(*block, *cond, then_, rest), &else_[..]))
    }

    /// Whether `copy` runs what `printed` runs: the same statements of the
    /// same blocks, with edge copies of the same values. `printed` may hold
    /// labels that jumps from elsewhere name; `copy`, which is left out of
    /// the text, may not.
    fn copy_of(&self, copy: &[Node], printed: &[Node]) -> bool {
        let mut copy = copy.iter().filter(|node| self.shows(node));
        let mut printed = printed
            .iter()
            .filter(|node| self.shows(node) && !matches!(node, Node::Label(_)));
        loop {
            match (copy.next(), printed.next()) {
                (None, None) => return true,
                (Some(x), Some(y)) if self.copy_of_node(x, y) => {}
                _ => return false,
            }
        }
    }

    fn copy_of_node(&self, copy: &Node, printed: &Node) -> bool {
        match (copy, printed) {
            (
                Node::Stmt(Stmt::Copy { var: p, source: x }),
                Node::Stmt(Stmt::Copy { var: q, source: y }),
            ) => p == q && self.same_operand(*x, *y),
            (
                Node::If {
                    block: p,
                    cond: c,
                    then_: t,
                    else_: e,
                },
                Node::If {
                    block: q,
                    cond: d,
                    then_: u,
                    else_: f,
                },
            ) => p == q && c == d && self.copy_of(t, u) && self.copy_of(e, f),
            // Both arms stand in the same loop or `switch`: a jump of one
            // goes where the same jump of the other does.
            (Node::Break { .. }, Node::Break { .. })
            | (Node::Continue { .. }, Node::Continue { .. }) => true,
            (Node::Goto { target: p, .. }, Node::Goto { target: q, .. }) => p == q,
            (x, y) => x == y,
        }
    }

    /// The tests an `if` stands for, one entry for each test taken in.
    ///
    /// `if (a) { if (b) X else Y } else Y` is `if (a && b) X else Y`, and
    /// `if (a) X else { if (b) X else Y }` is `if (a || b) X else Y`: the
    /// copies of an arm print once. Either side may be a joined test
    /// itself: `if (a) { if (b) X else if (c) Y else X } else X` is
    /// `if (a && !b && c) Y else X`. An arm counts as a test only when
    /// nothing in it prints before or after its `if`, other than calls
    /// printed in the test itself, so what runs and what is tested, and in
    /// which order, stays as it is.
    ///
    /// A nested `if` can stand for a test at any number of its own tests:
    /// in `if (a) Z else { if (b) X else Z }`, where `Z` is `if (c) X else
    /// Y`, taking `c` into `b`'s test first would hide `Z`. So each length
    /// is offered, the longest first.
    fn absorb<'n>(&self, first: Joined<'n>, depth: usize, steps: &mut usize) -> Vec<Joined<'n>> {
        let mut stages = vec![first];
        loop {
            let now = stages.last().expect("never empty");
            if now.test.len() >= MAX_JOINED_TESTS {
                return stages;
            }
            let mut found = None;
            // An arm whose own `if` goes to the other arm.
            for (arm, other, any) in [(now.then_, now.else_, false), (now.else_, now.then_, true)] {
                if depth >= MAX_JOINED_DEPTH || *steps == 0 {
                    break;
                }
                // `if (b) X; Y` where X never falls through is `if (b) X
                // else Y`.
                let ride = self.worth(other);
                let forms = [self.lone_test(arm, ride), self.guard(arm, ride)];
                let taken = forms
                    .into_iter()
                    .flatten()
                    .find_map(|(before, node, after)| {
                        if *steps == 0 {
                            return None;
                        }
                        *steps -= 1;
                        let stages = self.absorb(node, depth + 1, steps);
                        stages.into_iter().rev().find_map(|inner| {
                            if self.copy_of(inner.else_, other) {
                                Some((before.clone(), inner, false, after))
                            } else if self.copy_of(inner.then_, other) {
                                Some((before.clone(), inner, true, after))
                            } else {
                                None
                            }
                        })
                    });
                let Some((before, inner, same_as_then, after)) = taken else {
                    continue;
                };
                // `||`: the shared arm is the outer `then`; `&&`: the
                // outer `else`. The inner test must lead to it when it
                // holds, or fails.
                let (inner_test, kept, copy) = if same_as_then {
                    (inner.test, inner.else_, inner.then_)
                } else {
                    (inner.test, inner.then_, inner.else_)
                };
                let inner_test = if same_as_then == any {
                    inner_test
                } else {
                    inner_test.negated()
                };
                let mut dropped = now.dropped.clone();
                dropped.extend(inner.dropped);
                dropped.extend([copy, after]);
                found = Some(Joined {
                    test: now.test.clone().join(any, inner_test.after(before)),
                    then_: if any { now.then_ } else { kept },
                    else_: if any { kept } else { now.else_ },
                    dropped,
                });
                break;
            }
            if found.is_none() && depth == 0 {
                found = self.choice(now);
            }
            match found {
                Some(next) => stages.push(next),
                None => return stages,
            }
        }
    }

    /// `if (a) { if (b) X else Y } else { if (c) X else Y }` is `if (a ? b
    /// : c) X else Y`: each path tests what it did, in the same order.
    fn choice<'n>(&self, now: &Joined<'n>) -> Option<Joined<'n>> {
        let mut steps = MAX_CHOICE_STEPS;
        let mut arm = |nodes: &'n [Node]| {
            // (An assignment stays before its test, on a line.)
            let forms = [self.lone_test(nodes, false), self.guard(nodes, false)];
            let mut found = Vec::new();
            for (before, node, after) in forms.into_iter().flatten() {
                if steps == 0 {
                    return found;
                }
                steps -= 1;
                let stages = self.absorb(node, 1, &mut steps);
                found
                    .extend((stages.into_iter().rev()).map(|inner| (before.clone(), inner, after)));
            }
            found
        };
        let yes = arm(now.then_);
        if yes.is_empty() {
            return None;
        }
        let no = arm(now.else_);
        for (before, a, after) in &yes {
            for (other_before, b, other_after) in &no {
                if now.test.len() + a.test.len() + b.test.len() > MAX_CHOICE_TESTS {
                    continue;
                }
                let swapped = if self.copy_of(b.then_, a.then_) && self.copy_of(b.else_, a.else_) {
                    false
                } else if self.copy_of(b.then_, a.else_) && self.copy_of(b.else_, a.then_) {
                    true
                } else {
                    continue;
                };
                let no = b.test.clone().after(other_before.clone());
                let mut dropped = now.dropped.clone();
                dropped.extend(a.dropped.iter().chain(&b.dropped).copied());
                dropped.extend([b.then_, b.else_, *after, *other_after]);
                return Some(Joined {
                    test: Test::Choice {
                        cond: Box::new(now.test.clone()),
                        yes: Box::new(a.test.clone().after(before.clone())),
                        no: Box::new(if swapped { no.negated() } else { no }),
                    },
                    then_: a.then_,
                    else_: a.else_,
                    dropped,
                });
            }
        }
        None
    }

    /// `absorb`, with all the tests it can take in.
    fn absorb_all<'n>(&self, first: Joined<'n>) -> Joined<'n> {
        let mut steps = MAX_JOINED_STEPS;
        self.absorb(first, 0, &mut steps)
            .pop()
            .expect("the `if` itself")
    }

    /// Take the `if`s that follow `joined` in `nodes`, from `index` on,
    /// into its test where its arm never falls through and is their arm
    /// too: `if (a) X; if (b) X;` is `if (a || b) X;`. Returns the index
    /// after the last one taken.
    fn absorb_following<'n>(
        &self,
        joined: &mut Joined<'n>,
        nodes: &'n [Node],
        index: usize,
    ) -> usize {
        let mut index = index;
        let mut steps = MAX_JOINED_STEPS;
        let mut first = self.absorb_all(joined.clone());
        if !self.shown(first.else_).is_empty() || !self.leaves(first.then_) {
            *joined = first;
            return index;
        }
        let mut next = index;
        // What prints nothing between two tests, or prints in the second,
        // runs just before the second.
        let mut between = Vec::new();
        let ride = self.worth(first.then_);
        loop {
            // (With an assignment the second test prints.)
            if ride
                && between.is_empty()
                && let Some((index, before, true)) = self.head(&nodes[next..], true)
            {
                next += index;
                between = before;
            }
            match nodes.get(next) {
                Some(Node::Stmt(hidden)) if self.silent(hidden) || self.folds(hidden) => {
                    next += 1;
                    between.push(hidden.clone());
                }
                Some(Node::Label(label)) if !self.named(*label) => {
                    next += 1;
                }
                Some(Node::If {
                    block,
                    cond,
                    then_,
                    else_,
                }) if first.test.len() < MAX_JOINED_TESTS => {
                    let mut match_of = |node: Joined<'n>| {
                        let stages = self.absorb(node, 0, &mut steps);
                        stages.into_iter().rev().find_map(|other| {
                            if self.copy_of(other.then_, first.then_) {
                                Some((other, true))
                            } else if self.copy_of(other.else_, first.then_) {
                                Some((other, false))
                            } else {
                                None
                            }
                        })
                    };
                    let mut end = next + 1;
                    let mut found = match_of(Joined::one(*block, *cond, then_, else_));
                    // `if (b) Y; X` where Y never falls through.
                    if found.is_none()
                        && let Some((_, node, empty)) = self.guard(&nodes[next..], false)
                    {
                        end = nodes.len();
                        found = match_of(node);
                        first.dropped.extend(found.is_some().then_some(empty));
                    }
                    let Some((other, same_as_then)) = found else {
                        break;
                    };
                    let (test, copy, rest) = if same_as_then {
                        (other.test, other.then_, other.else_)
                    } else {
                        (other.test.negated(), other.else_, other.then_)
                    };
                    first.test = first
                        .test
                        .join(true, test.after(std::mem::take(&mut between)));
                    first.dropped.extend(other.dropped);
                    first.dropped.push(copy);
                    // The empty `else` this one takes the place of.
                    first.dropped.push(first.else_);
                    first.else_ = rest;
                    next = end;
                    index = next;
                    if !self.shown(rest).is_empty() {
                        break;
                    }
                }
                _ => break,
            }
        }
        *joined = first;
        index
    }
}

/// Whether a `break` in `nodes` leaves the construct that holds them.
pub(crate) fn contains_break(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Break { .. } => true,
        Node::If { then_, else_, .. } => contains_break(then_) || contains_break(else_),
        _ => false,
    })
}
