//! The short way out first (the readable-structure layer).
//!
//! Code nested deep in `if`s and loops reads as it would have been written
//! once the arm that leaves comes first:
//!
//! * [`Flat::else_out`]: `if (c) { A } else { B }` where `A` never runs off
//!   its end is `if (c) { A } B`.
//! * [`Flat::early`]: `if (c) { B }` at the end of a loop's body is
//!   `if (!c) continue; B`; before a lone `return` it is `if (!c) return; B
//!   return;`, and before a label, where the text is nested very deep,
//!   `if (!c) goto L; B L:`.
//! * [`Flat::found`]: `while (true) { P; if (c) { A; break; } Q } S`, whose
//!   `A` is long, is `while (true) { P; if (c) break; Q } A; S`: the usual
//!   search loop. The loop's other `break`s go where they did, by the jump
//!   that follows the loop or a `goto`.
//!
//! * [`shorter`]: where both arms leave, the printer has the one that nests
//!   less deep first, `if (!c) { B } A`, also where one test of an `||` or
//!   `&&` stands for several of the tree.
//!
//! The same nodes run in the same order; only where they stand changes. The
//! caller compares the lines, jumps and depth of the two texts.

use super::block_order::{MAX_NODES, label_once, lists, quiet, size};
use super::emit::Node;
use super::hir::BlockId;
use super::structure_merge::{
    Lines, MAX_FOLD_DEPTH, cost, for_each_list, lands, leaves, lone_if, nesting, shown, text_cost,
};

/// Levels of constructs in code that goes one level up.
const MIN_LEVELS: usize = 2;
/// The same where it costs a repeated `return`.
const MIN_RETURN_LEVELS: usize = 3;
/// The same, and the depth of the place, where it costs a `goto`.
const MIN_JUMP_LEVELS: usize = 3;
const MIN_JUMP_DEPTH: usize = 6;
/// Lines of the code a search loop finds that go behind the loop.
const MIN_FOUND: u32 = 8;
/// Depth of nesting a reader takes without effort.
const EASY_DEPTH: usize = 6;

pub(super) struct Flat<'a> {
    pub(super) used: &'a mut [bool],
    pub(super) lines: &'a Lines<'a>,
    /// Headers of the loops that print as `for`, sorted.
    pub(super) for_loops: &'a [BlockId],
    pub(super) changed: bool,
}

/// What running off the end of a list does.
#[derive(Clone, Copy, PartialEq)]
enum End {
    /// The next pass of the loop it is the body of.
    Loop(BlockId),
    /// The step of a `for`, the last statement of its body here, and then
    /// the next pass: `continue` goes there too.
    Step,
    Other,
}

/// Lay the short arms out first; whether anything changed.
pub(super) fn flatten(
    nodes: &mut Vec<Node>,
    used: &mut [bool],
    lines: &Lines,
    for_loops: &[BlockId],
) -> bool {
    if size(nodes) > MAX_NODES || nesting(nodes) <= MIN_LEVELS {
        return false;
    }
    label_once(nodes, used);
    let mut flat = Flat {
        used,
        lines,
        for_loops,
        changed: false,
    };
    flat.list(nodes, End::Other, 0);
    flat.changed
}

/// About how much of a text stands deeper than is easy to read.
pub(super) fn deep(nodes: &[Node]) -> u32 {
    fn walk(nodes: &[Node], depth: usize) -> u32 {
        let own = depth.saturating_sub(EASY_DEPTH) as u32;
        nodes
            .iter()
            .map(|node| {
                let line = if shown(std::slice::from_ref(node)) {
                    own
                } else {
                    0
                };
                line + match node {
                    // `else if` stands no deeper than its `if`, nor does
                    // the other arm where one leaves.
                    Node::If { then_, else_, .. } if lone_if(else_) || leaves(then_) => {
                        walk(then_, depth + 1) + walk(else_, depth)
                    }
                    Node::If { then_, else_, .. } if leaves(else_) => {
                        walk(then_, depth) + walk(else_, depth + 1)
                    }
                    node => lists(node)
                        .into_iter()
                        .map(|list| walk(list, depth + 1))
                        .sum::<u32>(),
                }
            })
            .sum()
    }
    walk(nodes, 1) / 4
}

/// Whether `first`, one of two arms that leave, is short beside `other` and
/// the code of `other` nested, so that it reads better one level up behind
/// `first`. Not where a jump may come to `first`: it would lead up the text.
pub(super) fn shorter(first: &[Node], other: &[Node], used: &[bool]) -> bool {
    let levels = nesting(other);
    levels >= MIN_LEVELS
        && nesting(first) < levels
        && cost(first) > 0
        && cost(first) < cost(other)
        && !labelled(first, used)
}

/// Whether a list has a label some jump names, or one an indirect jump lands
/// at.
fn labelled(nodes: &[Node], used: &[bool]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Label(block) => used.get(*block as usize) != Some(&false),
        Node::Landing { .. } => true,
        node => lists(node).into_iter().any(|list| labelled(list, used)),
    })
}

impl Flat<'_> {
    fn list(&mut self, list: &mut Vec<Node>, end: End, depth: usize) {
        if depth > MAX_FOLD_DEPTH {
            return;
        }
        let mut index = 0;
        while index < list.len() {
            if self.else_out(list, index) || self.found(list, index, end, depth) {
                self.changed = true;
                continue;
            }
            if self.early(list, index, end, depth) {
                self.changed = true;
            }
            match &mut list[index] {
                Node::DoWhile { body, latch, .. } => {
                    let end = End::Loop(*latch);
                    self.list(body, end, depth + 1);
                }
                Node::Loop { body, header } => {
                    let end = End::Loop(*header);
                    self.list(body, end, depth + 1);
                }
                Node::While { body, header, .. } => {
                    let end = if self.for_loops.binary_search(header).is_ok() {
                        End::Step
                    } else {
                        End::Loop(*header)
                    };
                    self.list(body, end, depth + 1);
                }
                node => for_each_list(node, |_, inner| self.list(inner, End::Other, depth + 1)),
            }
            index += 1;
        }
    }

    fn cost(&self, nodes: &[Node]) -> u32 {
        text_cost(nodes, self.used, self.lines)
    }

    fn quiet(&self, nodes: &[Node]) -> bool {
        nodes.iter().all(|node| quiet(node, self.used))
    }

    /// `if (c) { A } else { B }` with an arm that leaves.
    fn else_out(&mut self, list: &mut Vec<Node>, at: usize) -> bool {
        let Node::If { then_, else_, .. } = &list[at] else {
            return false;
        };
        if self.quiet(then_) || self.quiet(else_) {
            return false;
        }
        let (then_leaves, else_leaves) = (leaves(then_), leaves(else_));
        // Of two arms that leave, the shorter goes first.
        let then_first = match (then_leaves, else_leaves) {
            (true, true) => cost(then_) <= cost(else_),
            (true, false) => true,
            (false, true) => false,
            (false, false) => return false,
        };
        let (first, other) = if then_first {
            (then_, else_)
        } else {
            (else_, then_)
        };
        if nesting(other) < MIN_LEVELS || cost(first) > cost(other) {
            return false;
        }
        let before = self.cost(&list[at..=at]);
        let kept = list[at].clone();
        let Node::If {
            cond, then_, else_, ..
        } = &mut list[at]
        else {
            unreachable!("an `if` stands here");
        };
        if !then_first {
            std::mem::swap(then_, else_);
            cond.negate = !cond.negate;
        }
        let other = std::mem::take(else_);
        let count = other.len();
        list.splice(at + 1..at + 1, other);
        if self.cost(&list[at..=at + count]) > before {
            list.splice(at..=at + count, [kept]);
            return false;
        }
        true
    }

    /// `if (c) { B }` with a jump to leave by when `c` does not hold.
    fn early(&mut self, list: &mut Vec<Node>, at: usize, end: End, depth: usize) -> bool {
        let Node::If {
            block,
            then_,
            else_,
            ..
        } = &list[at]
        else {
            return false;
        };
        let block = *block;
        let (body, in_then) = match (self.quiet(then_), self.quiet(else_)) {
            (false, true) => (then_, true),
            (true, false) => (else_, false),
            _ => return false,
        };
        let levels = nesting(body);
        if levels < MIN_LEVELS {
            return false;
        }
        let next = (at + 1..list.len()).find(|&next| !quiet(&list[next], self.used));
        let jump = match (next, end) {
            (None, End::Loop(_)) => Node::Continue { block },
            (Some(next), End::Step) if next + 1 == list.len() => Node::Continue { block },
            (Some(next), _) if levels >= MIN_RETURN_LEVELS => match &list[next] {
                Node::Exit { block } if self.cost(&list[next..=next]) <= 1 => {
                    Node::Exit { block: *block }
                }
                Node::Label(label)
                    if levels >= MIN_JUMP_LEVELS && depth + levels >= 2 * MIN_JUMP_DEPTH =>
                {
                    Node::Goto {
                        block,
                        target: *label,
                    }
                }
                Node::Break { block } if depth >= MIN_JUMP_DEPTH => Node::Break { block: *block },
                Node::Continue { block } => Node::Continue { block: *block },
                _ => return false,
            },
            _ => return false,
        };
        let Node::If {
            cond, then_, else_, ..
        } = &mut list[at]
        else {
            unreachable!("an `if` stands here");
        };
        if in_then {
            std::mem::swap(then_, else_);
            cond.negate = !cond.negate;
        }
        let body = std::mem::take(else_);
        then_.push(jump);
        list.splice(at + 1..at + 1, body);
        true
    }

    /// `while (true) { P; if (c) { A; break; } Q } S`.
    fn found(&mut self, list: &mut Vec<Node>, at: usize, end: End, depth: usize) -> bool {
        let Node::Loop { body, .. } = &list[at] else {
            return false;
        };
        let Some((place, in_then)) = body.iter().enumerate().find_map(|(place, node)| {
            let Node::If { then_, else_, .. } = node else {
                return None;
            };
            let long = |arm: &[Node], other: &[Node]| {
                self.quiet(other)
                    && leaves(arm)
                    && cost(arm) >= MIN_FOUND
                    && nesting(arm) >= MIN_LEVELS
                    && !continues(arm)
                    && !lands(arm)
            };
            if long(then_, else_) {
                Some((place, true))
            } else if long(else_, then_) {
                Some((place, false))
            } else {
                None
            }
        }) else {
            return false;
        };
        let Node::If { then_, else_, .. } = &body[place] else {
            unreachable!("an `if` stands here");
        };
        let found = if in_then { then_ } else { else_ };
        let ends = matches!(found.last(), Some(Node::Break { .. }));
        let inner = breaks(&found[..found.len() - usize::from(ends)]);
        let others = breaks(&body[..place]) + breaks(&body[place + 1..]);
        // Where a `break` led.
        let next = (at + 1..list.len()).find(|&next| !quiet(&list[next], self.used));
        let label = list[at + 1..next.unwrap_or(list.len())]
            .iter()
            .find_map(|node| match node {
                Node::Label(label) => Some(*label),
                _ => None,
            });
        let mut named = None;
        let jump = match next.map(|next| &list[next]) {
            Some(node @ (Node::Break { .. } | Node::Continue { .. } | Node::Goto { .. })) => {
                Some(node.clone())
            }
            Some(Node::Exit { block }) if self.cost(&[Node::Exit { block: *block }]) <= 1 => {
                Some(Node::Exit { block: *block })
            }
            Some(Node::Label(label)) => Some(Node::Goto {
                block: *label,
                target: *label,
            }),
            None if matches!(end, End::Loop(_)) => Some(Node::Continue { block: 0 }),
            Some(_) if depth >= MIN_JUMP_DEPTH && inner + others <= 2 => label.map(|label| {
                named = Some(label);
                Node::Goto {
                    block: label,
                    target: label,
                }
            }),
            _ => None,
        };
        if inner + others > 0 && jump.is_none()
            // A `break` or `continue` that stays in the loop would be its own.
            || others > 0
                && matches!(jump, Some(Node::Break { .. } | Node::Continue { .. }))
        {
            return false;
        }
        // Not where another `if` of the loop leaves by its `break` alone:
        // that is the loop's own end.
        if others > 0 && depth < 2 && matches!(jump, Some(Node::Goto { .. })) {
            return false;
        }
        let Node::Loop { body, .. } = &mut list[at] else {
            unreachable!("a loop stands here");
        };
        if let Some(jump) = &jump
            && inner + others > 0
        {
            leave_by(body, jump, ends.then_some((place, in_then)));
            if let Some(label) = named {
                self.used[label as usize] = true;
            }
        }
        let Node::If {
            block,
            then_,
            else_,
            ..
        } = &mut body[place]
        else {
            unreachable!("an `if` stands here");
        };
        let mut found = std::mem::replace(
            if in_then { then_ } else { else_ },
            vec![Node::Break { block: *block }],
        );
        if ends {
            found.pop();
        }
        list.splice(at + 1..at + 1, found);
        true
    }
}

/// The `break`s of a loop's body that leave it, in `if` arms.
fn breaks(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            Node::Break { .. } => 1,
            Node::If { then_, else_, .. } => breaks(then_) + breaks(else_),
            _ => 0,
        })
        .sum()
}

/// Whether a list holds a `continue` of the loop it is in.
fn continues(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Continue { .. } => true,
        Node::If { .. } | Node::Switch { .. } | Node::Once { .. } => {
            lists(node).into_iter().any(continues)
        }
        _ => false,
    })
}

/// Make every `break` of the loop's body `jump`, but the one that ends the
/// arm `kept` names.
fn leave_by(nodes: &mut [Node], jump: &Node, kept: Option<(usize, bool)>) {
    for (index, node) in nodes.iter_mut().enumerate() {
        match node {
            Node::Break { block } => {
                let from = *block;
                *node = match jump {
                    Node::Goto { target, .. } => Node::Goto {
                        block: from,
                        target: *target,
                    },
                    Node::Break { .. } => Node::Break { block: from },
                    Node::Continue { .. } => Node::Continue { block: from },
                    other => other.clone(),
                };
            }
            Node::If { then_, else_, .. } => {
                for (in_then, arm) in [(true, then_), (false, else_)] {
                    let whole = if kept == Some((index, in_then)) {
                        arm.len() - 1
                    } else {
                        arm.len()
                    };
                    leave_by(&mut arm[..whole], jump, None);
                }
            }
            _ => {}
        }
    }
}
