//! Shared tails printed once (the readable-structure layer,
//! `PassSet::READABLE_STRUCTURE`, docs/pseudocode-semantics.md "Shared
//! tails").
//!
//! The layout copies a short tail or region wherever it is reached
//! (`emit::Builder::duplicate`). Under the readable-structure layer every
//! copied block starts with its label, which no jump names yet. When two or
//! more places of the tree hold the same node list from a block's label to
//! the end of their sequence, the copies run the same statements from the
//! same state: every copy is the same blocks with the same values and
//! variables. One copy is kept (the least nested, then the last, so that
//! jumps go forward) and its label is named; every other copy is replaced by
//! `goto` to it. The jump runs exactly what the copy did.
//!
//! A tail that falls through is shared only with copies whose end leads to
//! the same place; one with a `break` or `continue` that leaves it only with
//! copies in the same loop or `switch`. No jump goes into a loop.
//!
//! A copy stays when it prints no more than the jump and the label would: a
//! return, one short statement. In the layout that is made first, before
//! `emit::build_inner` compares the finished texts, a tail is shared only
//! where each jump saves `MIN_SAVING_PER_GOTO` lines.
//!
//! Arms the text prints once for several tests (`joined_tests`) count as
//! one copy, and are replaced together or not at all. A copy is not replaced
//! when it holds a label some jump names or the landing of an indirect jump.
//!
//! Where both arms of an `if` end in the same code, it goes behind the `if`
//! (`share_arm_ends`), with no jump.

use std::collections::HashMap;

use super::emit::{Cond, Node, Stmt};
use super::hir::{BlockId, ValueId};
use super::joined_tests::{Arms, Joined};

/// Set on the block of the label the layout puts at the start of each
/// copied block (`emit::Builder::duplicate_to`, `copy_region`), so that it
/// is told from the label of the block where it is laid out once. Cleared
/// (or the label dropped) before anything else reads the tree.
pub(crate) const COPY_MARK: BlockId = 1 << 31;

/// Printed lines a tail must hold to be shared in the layout made first,
/// where each jump must also save `MIN_SAVING_PER_GOTO` lines.
const MIN_MERGED_COST: u32 = 4;
/// Printed lines a tail must hold for its copies to be replaced by jumps
/// where that makes the text shorter: a copy of two lines is as short as
/// the jump and the label.
const MIN_SHARED_COST: u32 = 3;
/// The same for a tail printed three times or more: a cleanup chain, which
/// C code writes once behind a label (`goto fail;`) as often as it repeats
/// it.
const MIN_CHAIN_COST: u32 = 2;
/// Copies of a tail, the kept one included, that make a cleanup chain.
const MIN_CHAIN_COPIES: usize = 3;
/// Jumps of the layout above which the layout made first shares no tails.
const MAX_LAYOUT_GOTOS: u32 = 16;
/// Lines each `goto` of a merge must save: a jump the reader follows is
/// worth several lines read twice.
const MIN_SAVING_PER_GOTO: i64 = 6;
/// Jumps made per function, and rounds of looking for copies.
const MAX_MERGES: u32 = 256;
const MAX_ROUNDS: usize = 16;
/// Sites compared per function and round.
const MAX_SITES: usize = 4_096;

/// Where a node list stands in the tree: the index of each enclosing node
/// and which of its lists holds the next step.
pub(crate) type Path = Vec<(usize, usize)>;

/// The innermost construct a jump word belongs to: how much of a path leads
/// into it (0 for the function) and its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Scope {
    steps: usize,
    number: usize,
}

/// Where control goes when it runs off the end of a list: before a node of
/// a list (both numbered as they are met).
type After = (usize, usize);

struct Site {
    path: Path,
    index: usize,
    block: BlockId,
    depth: usize,
    from: BlockId,
    cost: u32,
    /// The copy may be replaced by a jump; when false it may still be kept.
    replaceable: bool,
    /// The label is named already: this copy is the one kept.
    named: bool,
    /// The copy may be the one kept: not a copy of a block whose label a
    /// jump of the layout names elsewhere.
    keepable: bool,
    /// Position in the order the text prints the tree.
    order: usize,
    /// Where the copy leads when it falls through.
    after: Option<After>,
    /// The loop, and the loop or `switch`, that hold it.
    in_loop: Scope,
    in_break: Scope,
    /// Whether a `break` or `continue` of the copy leaves it.
    jumps_out: bool,
    /// The text leaves this copy out: it is in an arm printed once for
    /// several tests, where that site stands.
    printed_at: Option<usize>,
}

/// Replace repeated copies of tails by jumps to one of them; returns the
/// number of jumps made. `copied` marks the blocks the layout copied:
/// their unnamed labels are removed afterwards, as the layout before the
/// layer had none.
pub(crate) fn merge_tails(
    nodes: &mut Vec<Node>,
    label_used: &mut [bool],
    copied: &[bool],
    causes: &mut Vec<(BlockId, BlockId, super::emit::GotoCause)>,
    chains: &mut Chains,
) -> u32 {
    // A copy's label: dropped where a jump of the layout names the block
    // (that label stands where the block is laid out), kept unnamed
    // otherwise.
    unmark_copies(nodes, label_used);
    let mut merged = 0;
    // The layout made first stays as it is where it needs many jumps
    // already; sharing more must then prove itself on the finished text.
    let mut layout_jumps = vec![0u32; label_used.len()];
    count_gotos(nodes, &mut layout_jumps);
    let crowded = layout_jumps.iter().sum::<u32>() > MAX_LAYOUT_GOTOS;
    if chains.enabled {
        chains.changed |= share_arm_ends(nodes, label_used, 0);
    }
    if chains.enabled || !crowded {
        for _ in 0..MAX_ROUNDS {
            let made = merge_round(nodes, label_used, causes, chains, crowded);
            merged += made;
            if made == 0 || merged >= MAX_MERGES {
                break;
            }
        }
    }
    drop_marks(nodes);
    strip_unused_labels(nodes, label_used, copied);
    merged
}

/// One round: the groups of equal copies the tree holds, those that save
/// most first, leaving a group that touches one changed before it to the
/// next round.
fn merge_round(
    nodes: &mut Vec<Node>,
    label_used: &mut [bool],
    causes: &mut Vec<(BlockId, BlockId, super::emit::GotoCause)>,
    chains: &mut Chains,
    crowded: bool,
) -> u32 {
    let sites = sites(nodes, label_used, chains);
    let mut groups = groups(nodes, &sites, chains, crowded);
    // Code that structure alone shares comes first: a larger group could
    // take a jump to say the same.
    groups.sort_by_key(|group| {
        let keep = &sites[group.keep];
        let behind = group
            .replaced
            .iter()
            .all(|&at| stands_behind(keep, &sites[at]));
        (!behind, std::cmp::Reverse(group.saving), keep.order)
    });
    let mut touched: Vec<usize> = Vec::new();
    let mut merged = 0;
    for group in groups {
        let own = || {
            group
                .replaced
                .iter()
                .chain(&group.left)
                .chain([&group.keep])
        };
        if merged + group.replaced.len() as u32 > MAX_MERGES
            || own().any(|&at| {
                touched.iter().any(|&other| {
                    inside(&sites[at], &sites[other]) || inside(&sites[other], &sites[at])
                })
            })
        {
            continue;
        }
        touched.extend(own());
        let block = sites[group.keep].block;
        for &at in &group.replaced {
            let site = &sites[at];
            let list = list_at_mut(nodes, &site.path);
            list.truncate(site.index);
            list.push(Node::Goto {
                block: site.from,
                target: block,
            });
            causes.push((site.from, block, super::emit::GotoCause::SharedTail));
            merged += 1;
        }
        if !group.long {
            chains.changed = true;
        }
        label_used[block as usize] = true;
        // The kept label is the only one of its block that stays: the
        // others are marked as copies, which are dropped at the end.
        mark_labels(nodes, block);
        let keep = &sites[group.keep];
        list_at_mut(nodes, &keep.path)[keep.index] = Node::Label(block);
    }
    merged
}

/// Whether `keep` ends a list that holds `copy` in an arm further up, so
/// that a jump from the copy to it can become an `else`
/// ([`fold_forward_jumps`]).
fn stands_behind(keep: &Site, copy: &Site) -> bool {
    let steps = keep.path.len();
    keep.in_loop == copy.in_loop
        && keep.in_break == copy.in_break
        && copy.path.len() > steps
        && copy.path[..steps] == keep.path[..]
        && copy.path[steps].0 < keep.index
}

/// Copies to merge: the one kept, those replaced, and those the text
/// prints as the kept one.
struct Group {
    keep: usize,
    replaced: Vec<usize>,
    left: Vec<usize>,
    /// Lines saved.
    saving: i64,
    /// Whether each jump saves `MIN_SAVING_PER_GOTO` lines.
    long: bool,
}

/// Where both arms of an `if` end in the same code, that code goes behind
/// the `if`: `if (c) { P; T } else { Q; T }` is `if (c) { P; } else { Q; }
/// T`. Arms that would both be left empty stay, and so does a jump or
/// return alone, which costs no more in both.
pub(super) fn share_arm_ends(list: &mut Vec<Node>, label_used: &[bool], depth: usize) -> bool {
    if depth > MAX_FOLD_DEPTH {
        return false;
    }
    let mut changed = false;
    for node in list.iter_mut() {
        for_each_list(node, |_, inner| {
            changed |= share_arm_ends(inner, label_used, depth + 1)
        });
    }
    let mut index = 0;
    while index < list.len() {
        if let Node::If { then_, else_, .. } = &mut list[index]
            && let Some((in_then, in_else)) = shared_end(then_, else_)
            && (shown(&then_[..in_then]) || shown(&else_[..in_else]))
            && !(cost(&then_[in_then..]) == 1 && leaves(&then_[in_then..]))
        {
            let named = names_labels(&else_[in_else..], label_used);
            if !named || !names_labels(&then_[in_then..], label_used) {
                let from_then = then_.split_off(in_then);
                let from_else = else_.split_off(in_else);
                let moved = if named { from_else } else { from_then };
                let count = moved.len();
                list.splice(index + 1..index + 1, moved);
                index += count;
                changed = true;
            }
        }
        index += 1;
    }
    changed
}

/// Where the longest common end of two lists starts in each, with the
/// labels before its first statement.
fn shared_end(a: &[Node], b: &[Node]) -> Option<(usize, usize)> {
    let runs = |node: &Node| !matches!(node, Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. }));
    let (mut at, mut bt) = (a.len(), b.len());
    let mut shared = None;
    while let (Some(x), Some(y)) = (
        a[..at].iter().rposition(runs),
        b[..bt].iter().rposition(runs),
    ) {
        if lands(&a[x..=x]) || !same_code(&a[x..=x], &b[y..=y]) {
            break;
        }
        (at, bt) = (x, y);
        shared = Some((x, y));
    }
    let labels = |list: &[Node], mut from: usize| {
        while from > 0 && matches!(list[from - 1], Node::Label(_)) {
            from -= 1;
        }
        from
    };
    shared.map(|(x, y)| (labels(a, x), labels(b, y)))
}

/// Whether a list holds the landing of an indirect jump.
pub(crate) fn lands(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Landing { .. } => true,
        Node::If { then_, else_, .. } => lands(then_) || lands(else_),
        Node::While { prelude, body, .. } => lands(prelude) || lands(body),
        Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => lands(body),
        Node::Switch { cases, default, .. } => {
            cases.iter().any(|case| lands(&case.body))
                || default.as_ref().is_some_and(|body| lands(body))
        }
        _ => false,
    })
}

/// Jumps to the label that follows: `if (c) { X; goto L; } R; L:` runs
/// `X` then `L` when `c` holds and `R` then `L` otherwise, which is
/// `if (c) { X; } else { R; } L:`; with `X` empty it is `if (!c) { R; }`.
/// An `else` arm `Y` that runs on takes `R` after it: `if (c) { X; } else
/// { Y; R; }` (and the same with the arms exchanged).
/// Each such jump is dropped, innermost lists first and from the label
/// backwards, so that a chain of them becomes `if ... else if ...`. A label
/// no jump names any more, and that no indirect jump of the function can
/// reach (`kept`), is no longer named. With `beyond`, the label falling off
/// the end of a list reaches (through the `if`s holding it) counts as
/// standing at that end: `if (a) { X; } else { Y; if (c) { Z; goto L; } W;
/// } L:` is `... if (c) { Z; } else { W; } } L:`. Returns the jumps
/// dropped.
pub(crate) fn fold_forward_jumps(
    nodes: &mut Vec<Node>,
    label_used: &mut [bool],
    kept: &[bool],
    beyond: bool,
) -> u32 {
    let mut folded = 0;
    for _ in 0..MAX_FOLD_ROUNDS {
        let before = folded;
        fold_list(nodes, None, beyond, label_used, 0, &mut folded);
        drop_jumps_to_next(nodes, None, label_used, 0, &mut folded);
        let mut shared = 0;
        fold_shared_jumps(nodes, 0, &mut shared);
        folded += shared;
        while folded < u32::MAX && inline_single_jump(nodes, label_used, kept) {
            folded += 1;
        }
        if folded == before && shared == 0 {
            break;
        }
    }
    if folded > 0 {
        let mut named = vec![false; label_used.len()];
        goto_targets(nodes, &mut named);
        for (block, used) in label_used.iter_mut().enumerate() {
            if *used && !named[block] && !kept.get(block).copied().unwrap_or(true) {
                *used = false;
            }
        }
    }
    folded
}

fn fold_list(
    list: &mut Vec<Node>,
    next: Option<BlockId>,
    beyond: bool,
    label_used: &[bool],
    depth: usize,
    folded: &mut u32,
) {
    if depth > MAX_FOLD_DEPTH {
        return;
    }
    for index in 0..list.len() {
        let after = if beyond {
            label_after(list, index + 1, next, label_used)
        } else {
            None
        };
        match &mut list[index] {
            Node::If { then_, else_, .. } => {
                fold_list(then_, after, beyond, label_used, depth + 1, folded);
                fold_list(else_, after, beyond, label_used, depth + 1, folded);
            }
            node => for_each_list(node, |_, inner| {
                fold_list(inner, None, beyond, label_used, depth + 1, folded)
            }),
        }
    }
    // Falling off the end of the list reaches `next`: an `if` whose arm
    // ends in a jump there folds as if the label stood at the end. The
    // label stands there while the list is folded, and goes again after.
    let virtual_label = next.filter(|&label| arm_jumps(list, label) > 0);
    if let Some(label) = virtual_label {
        list.push(Node::Label(label));
    }
    fold_before_labels(list, beyond, label_used, folded);
    if let Some(label) = virtual_label {
        let last = list.pop();
        debug_assert_eq!(last, Some(Node::Label(label)));
    }
}

/// Whether control leaves `arm` only by jumps to `label` with only `if`
/// arms around them, or by statements that never fall through: then
/// `fall` can make exactly the jumps' paths run off its end.
fn falls_only_by_jumps(arm: &[Node], label: BlockId) -> bool {
    let jumps = arm_jumps(arm, label);
    jumps > 0 && never_falls_through(arm) && all_jumps(arm, label) == jumps
}

/// Every jump to `label` in `nodes`, however nested.
fn all_jumps(nodes: &[Node], label: BlockId) -> u32 {
    nodes
        .iter()
        .map(|node| match node {
            Node::Goto { target, .. } => u32::from(*target == label),
            Node::If { then_, else_, .. } => all_jumps(then_, label) + all_jumps(else_, label),
            Node::While { prelude, body, .. } => all_jumps(prelude, label) + all_jumps(body, label),
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                all_jumps(body, label)
            }
            Node::Switch { cases, default, .. } => {
                cases
                    .iter()
                    .map(|case| all_jumps(&case.body, label))
                    .sum::<u32>()
                    + default.as_ref().map_or(0, |body| all_jumps(body, label))
            }
            _ => 0,
        })
        .sum()
}

/// Rewrite `list`, which never falls through and whose jumps to `label`
/// stand in `if` arms only (`falls_only_by_jumps`), so that its paths that
/// jumped to `label` run off its end instead and no other path does: a
/// last `goto label` goes, a last `if` has its arms rewritten alike, and
/// jumps before the last node fold with the label standing at the end
/// (`fold_before_labels`). Only valid where running off the end of `list`
/// reaches `label`.
fn fall(list: &mut Vec<Node>, label: BlockId, label_used: &[bool], folded: &mut u32) {
    let last = list.iter().rposition(|node| {
        !matches!(
            node,
            Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. })
        )
    });
    if let Some(at) = last {
        match &mut list[at] {
            Node::Goto { target, .. } if *target == label => {
                list.remove(at);
                *folded += 1;
            }
            Node::If { then_, else_, .. } => {
                for arm in [then_, else_] {
                    if arm_jumps(arm, label) > 0 {
                        fall(arm, label, label_used, folded);
                    }
                }
            }
            _ => {}
        }
    }
    if arm_jumps(list, label) > 0 {
        list.push(Node::Label(label));
        fold_before_labels(list, true, label_used, folded);
        let end = list.pop();
        debug_assert_eq!(end, Some(Node::Label(label)));
    }
}

/// `fold_list` for the labels of `list` itself, from the last backwards.
/// With `beyond`, an arm control leaves only by jumps to the label or for
/// good (`falls_only_by_jumps`) has its jumps' paths run off its end
/// (`fall`), and what stands before the label moves to the other arm.
fn fold_before_labels(list: &mut Vec<Node>, beyond: bool, label_used: &[bool], folded: &mut u32) {
    let mut label_at = list.len();
    while label_at > 0 {
        label_at -= 1;
        let Node::Label(label) = list[label_at] else {
            continue;
        };
        if !label_used.get(label as usize).copied().unwrap_or(false) {
            continue;
        }
        // From the label backwards: each `if` one of whose arms ends in a
        // jump to it. The other arm then runs on into what stands between
        // the `if` and the label, which moves to its end.
        let mut at = label_at;
        while at > 0 {
            at -= 1;
            let Node::If { then_, else_, .. } = &list[at] else {
                continue;
            };
            let jumps = |arm: &[Node]| matches!(arm.last(), Some(Node::Goto { target, .. }) if *target == label);
            let in_then = jumps(then_);
            // `if (a) { P; if (c) { Q; goto L; } return; } R; L:` is `if (a)
            // { P; if (c) { Q; } else { return; } } else { R; } L:`.
            if beyond
                && let (by_then, by_else) = (
                    falls_only_by_jumps(then_, label),
                    falls_only_by_jumps(else_, label),
                )
                && by_then != by_else
            {
                let rest: Vec<Node> = list.drain(at + 1..label_at).collect();
                let Node::If {
                    block,
                    cond,
                    mut then_,
                    mut else_,
                } = list.remove(at)
                else {
                    unreachable!("an `if` stands here");
                };
                if by_then {
                    fall(&mut then_, label, label_used, folded);
                    else_.extend(rest);
                } else {
                    fall(&mut else_, label, label_used, folded);
                    then_.extend(rest);
                }
                let (negate, then_, else_) = if !shown(&then_) {
                    (!cond.negate, else_, then_)
                } else {
                    (cond.negate, then_, else_)
                };
                list.insert(
                    at,
                    Node::If {
                        block,
                        cond: super::emit::Cond {
                            value: cond.value,
                            negate,
                        },
                        then_,
                        else_,
                    },
                );
                label_at = at + 1;
                continue;
            }
            // `if (a) { P; if (c) goto L; Q; } else { E; } R; L:` with `Q`
            // never falling through is `if (a) { P; if (!c) { Q; } } else
            // { E; R; } L:`: falling out of the first arm reaches `L`.
            if !in_then && let Some((inner, in_then)) = nested_jump(then_, label) {
                let rest: Vec<Node> = list.drain(at + 1..label_at).collect();
                let Node::If {
                    then_: ref mut arm,
                    ref mut else_,
                    ..
                } = list[at]
                else {
                    unreachable!("an `if` stands here");
                };
                let after: Vec<Node> = arm.drain(inner + 1..).collect();
                let Node::If {
                    block,
                    cond,
                    then_: inner_then,
                    else_: inner_else,
                } = arm.remove(inner)
                else {
                    unreachable!("an `if` stands here");
                };
                let mut tail = if in_then { inner_else } else { inner_then };
                tail.extend(after);
                arm.push(Node::If {
                    block,
                    cond: super::emit::Cond {
                        value: cond.value,
                        negate: cond.negate != in_then,
                    },
                    then_: tail,
                    else_: Vec::new(),
                });
                else_.extend(rest);
                *folded += 1;
                label_at = at + 1;
                continue;
            }
            // Both arms jumping is the jumps' own business
            // (`drop_jumps_to_next` once nothing stands between).
            if in_then == jumps(else_) {
                continue;
            }
            let rest: Vec<Node> = list.drain(at + 1..label_at).collect();
            let Node::If {
                block,
                cond,
                mut then_,
                mut else_,
            } = list.remove(at)
            else {
                unreachable!("an `if` stands here");
            };
            if in_then {
                then_.pop();
                else_.extend(rest);
            } else {
                else_.pop();
                then_.extend(rest);
            }
            let (negate, then_, else_) = if !shown(&then_) {
                (!cond.negate, else_, then_)
            } else {
                (cond.negate, then_, else_)
            };
            list.insert(
                at,
                Node::If {
                    block,
                    cond: super::emit::Cond {
                        value: cond.value,
                        negate,
                    },
                    then_,
                    else_,
                },
            );
            *folded += 1;
            label_at = at + 1;
        }
        label_at = label_at.min(list.len());
    }
}

/// `if (c) J; S; J` where `J` is one jump (`break`, `continue`, `goto L`
/// or an exit) and `S` one statement is `if (!c) S; J`: either way `J`
/// runs after `S` exactly when `c` is false. Returns the `goto`s dropped.
fn fold_shared_jumps(list: &mut Vec<Node>, depth: usize, dropped: &mut u32) {
    if depth > MAX_FOLD_DEPTH {
        return;
    }
    for node in list.iter_mut() {
        for_each_list(node, |_, inner| {
            fold_shared_jumps(inner, depth + 1, dropped)
        });
    }
    let jump = |node: &Node| {
        matches!(
            node,
            Node::Break { .. } | Node::Continue { .. } | Node::Goto { .. } | Node::Exit { .. }
        )
    };
    let same = |a: &Node, b: &Node| match (a, b) {
        (Node::Break { .. }, Node::Break { .. })
        | (Node::Continue { .. }, Node::Continue { .. }) => true,
        (Node::Goto { target: p, .. }, Node::Goto { target: q, .. }) => p == q,
        (Node::Exit { block: p }, Node::Exit { block: q }) => p == q,
        _ => false,
    };
    let quiet = |node: &Node| {
        matches!(
            node,
            Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. })
        )
    };
    // The shown nodes of the list's end: `if (c) J`, `S`, `J`.
    let shown_at: Vec<usize> = (0..list.len()).filter(|&at| !quiet(&list[at])).collect();
    let [.., test, statement, last] = shown_at[..] else {
        return;
    };
    let Node::If { then_, else_, .. } = &list[test] else {
        return;
    };
    let arm: Vec<&Node> = then_.iter().filter(|node| !quiet(node)).collect();
    if !else_.iter().all(quiet)
        || arm.len() != 1
        || !jump(arm[0])
        || !same(arm[0], &list[last])
        || !matches!(list[statement], Node::Stmt(_))
        // No label may stand between the test and the jump: nothing else
        // enters there.
        || list[test + 1..last]
            .iter()
            .any(|node| matches!(node, Node::Label(_)))
    {
        return;
    }
    let moved: Vec<Node> = list.drain(test + 1..last).collect();
    let Node::If { block, cond, .. } = list.remove(test) else {
        unreachable!("an `if` stands here");
    };
    if matches!(list[test], Node::Goto { .. }) {
        *dropped += 1;
    }
    list.insert(
        test,
        Node::If {
            block,
            cond: super::emit::Cond {
                value: cond.value,
                negate: !cond.negate,
            },
            then_: moved,
            else_: Vec::new(),
        },
    );
}

/// Where in `arm` stands an `if` one of whose arms is only `goto label;`,
/// and whether that arm is the `then` arm, when what runs after the test
/// otherwise (the other arm and the rest of `arm`) never falls through.
fn nested_jump(arm: &[Node], label: BlockId) -> Option<(usize, bool)> {
    // The arm dropped holds nothing but the jump and memory joins (no label
    // another jump names, no hidden save that runs).
    let only_jump = |nodes: &[Node]| {
        let jump: Vec<&Node> = nodes
            .iter()
            .filter(|node| !matches!(node, Node::Stmt(Stmt::MemJoin { .. })))
            .collect();
        matches!(jump[..], [Node::Goto { target, .. }] if *target == label)
    };
    arm.iter().enumerate().find_map(|(at, node)| {
        let Node::If { then_, else_, .. } = node else {
            return None;
        };
        let (in_then, other) = if only_jump(then_) {
            (true, else_)
        } else if only_jump(else_) {
            (false, then_)
        } else {
            return None;
        };
        let mut tail: Vec<Node> = other.clone();
        tail.extend(arm[at + 1..].iter().cloned());
        (shown(&tail) && never_falls_through(&tail)).then_some((at, in_then))
    })
}

/// Rounds of `fold_list` and `drop_jumps_to_next`, each of which can make
/// work for the other.
const MAX_FOLD_ROUNDS: usize = 4;

/// The label control reaches by falling off the end of `list`, when that
/// is a named label: `next` is the one after the construct holding it.
pub(crate) fn label_after(
    list: &[Node],
    from: usize,
    next: Option<BlockId>,
    label_used: &[bool],
) -> Option<BlockId> {
    for node in &list[from..] {
        match node {
            Node::Label(block) if label_used.get(*block as usize).copied().unwrap_or(false) => {
                return Some(*block);
            }
            Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. }) => {}
            _ => return None,
        }
    }
    next
}

/// A `goto` that is the last thing its list runs, to the label control
/// reaches anyway when the list ends, does nothing: it is dropped. `next`
/// is the named label falling off the end of `list` reaches; a loop body
/// and a switch case go elsewhere, so theirs is none.
fn drop_jumps_to_next(
    list: &mut Vec<Node>,
    next: Option<BlockId>,
    label_used: &[bool],
    depth: usize,
    dropped: &mut u32,
) {
    if depth > MAX_FOLD_DEPTH {
        return;
    }
    for index in 0..list.len() {
        let after = label_after(list, index + 1, next, label_used);
        match &mut list[index] {
            Node::If { then_, else_, .. } => {
                drop_jumps_to_next(then_, after, label_used, depth + 1, dropped);
                drop_jumps_to_next(else_, after, label_used, depth + 1, dropped);
            }
            node => for_each_list(node, |_, inner| {
                drop_jumps_to_next(inner, None, label_used, depth + 1, dropped)
            }),
        }
    }
    let last = list.iter().rposition(|node| {
        !matches!(
            node,
            Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. })
        )
    });
    if let Some(at) = last
        && let Node::Goto { target, .. } = list[at]
        && Some(target) == label_after(list, at + 1, next, label_used)
        // An arm left empty would print as `if (c) {}`: kept as it is.
        && shown(&list[..at])
    {
        list.remove(at);
        *dropped += 1;
    }
}

/// Whether a list prints a statement, a test or a jump.
pub(crate) fn shown(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| {
        !matches!(
            node,
            Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. })
        )
    })
}

/// A labelled tail reached only by one `goto` moves to that `goto`: `goto
/// L; ... X; return; L: R` where nothing falls into `L` (what stands
/// before it never falls through), `R` runs to the end of its sequence and
/// never falls through, and no `break` or `continue` in `R` leaves it, is
/// `R; ... X; return;`. The jump and the label go; `R` runs exactly where
/// the jump led. Returns whether one moved.
fn inline_single_jump(nodes: &mut Vec<Node>, label_used: &[bool], kept: &[bool]) -> bool {
    let mut count = vec![0u32; label_used.len()];
    count_gotos(nodes, &mut count);
    let mut found = None;
    find_inlinable(nodes, &mut Vec::new(), label_used, kept, &count, &mut found);
    let Some((path, at, label)) = found else {
        return false;
    };
    let moved: Vec<Node> = list_at_mut(nodes, &path).drain(at..).collect();
    let Some((goto_path, goto_at)) = find_goto(nodes, &mut Vec::new(), label) else {
        // Not reachable: the one jump was counted. Put the tail back.
        list_at_mut(nodes, &path).extend(moved);
        return false;
    };
    let list = list_at_mut(nodes, &goto_path);
    list.splice(goto_at..=goto_at, moved);
    true
}

/// Most `do { ... } while (0)` blocks made per function.
const MAX_ONCE_BLOCKS: u32 = 256;

/// Forward jumps that `break` can make: `L` stands in a list after every
/// `goto L` of the tree, each of which lies in that list from index `s` on
/// with only `if` arms between it and the list. Then `X[s..]; L:` is `do {
/// X[s..]; } while (0); L:` with each `goto L` a `break`: the jump and the
/// `break` both go on at `L`, and nothing else changes. A label heading a
/// loop's body or a `while`'s prelude counts as standing where the loop
/// does: entering there runs the loop from its start. The range must hold
/// no `break` or `continue` that would then leave the new block instead of
/// what held it, and no jump to `L` may come from an indirect jump's
/// landing. A label an indirect jump may reach (`kept`) stays named.
/// Labels are tried from the last of each list backwards, so that nested
/// ranges (a cleanup chain `goto f3; ... f3: ...; f2: ...; f1: ...`) nest
/// their blocks. Returns the jumps replaced.
pub(crate) fn break_forward_jumps(
    nodes: &mut Vec<Node>,
    label_used: &mut [bool],
    kept: &[bool],
) -> u32 {
    let mut replaced = 0;
    for _ in 0..MAX_ONCE_BLOCKS {
        let mut count = vec![0u32; label_used.len()];
        count_gotos(nodes, &mut count);
        let mut landed = vec![false; label_used.len()];
        landing_targets(nodes, &mut landed);
        let Some((path, start, end, label)) = find_once(nodes, &mut Vec::new(), &count, &landed)
        else {
            break;
        };
        let list = list_at_mut(nodes, &path);
        let mut body: Vec<Node> = list.drain(start..end).collect();
        replaced += to_breaks(&mut body, label);
        list.insert(start, Node::Once { body });
        if !kept.get(label as usize).copied().unwrap_or(true) {
            label_used[label as usize] = false;
        }
    }
    replaced
}

/// The label a jump reaches by running `node` from its start: the node's
/// own, or that heading the body of a loop (or the prelude of a `while`)
/// with nothing printed before it.
fn heading_label(node: &Node) -> Option<BlockId> {
    let first = |nodes: &[Node]| {
        nodes
            .iter()
            .find(|node| !matches!(node, Node::Stmt(Stmt::MemJoin { .. })))
            .and_then(|node| match node {
                Node::Label(block) => Some(*block),
                _ => None,
            })
    };
    match node {
        Node::Label(block) => Some(*block),
        Node::DoWhile { body, .. } | Node::Loop { body, .. } => first(body),
        Node::While { prelude, .. } => first(prelude),
        _ => None,
    }
}

fn find_once(
    list: &[Node],
    path: &mut Path,
    count: &[u32],
    landed: &[bool],
) -> Option<(Path, usize, usize, BlockId)> {
    if path.len() > MAX_FOLD_DEPTH {
        return None;
    }
    for end in (1..list.len()).rev() {
        let Some(label) = heading_label(&list[end]) else {
            continue;
        };
        let jumps = count.get(label as usize).copied().unwrap_or(0);
        if jumps == 0 || landed.get(label as usize).copied().unwrap_or(true) {
            continue;
        }
        let mut found = 0;
        let mut start = end;
        for (index, node) in list[..end].iter().enumerate() {
            let here = arm_jumps(std::slice::from_ref(node), label);
            if here > 0 && start == end {
                start = index;
            }
            found += here;
        }
        if found == jumps
            && start < end
            && !only_jumps(&list[start..end], label)
            && !captures(&list[start..end], false)
        {
            return Some((path.clone(), start, end, label));
        }
    }
    for (index, node) in list.iter().enumerate() {
        let lists: Vec<(usize, &[Node])> = match node {
            Node::If { then_, else_, .. } => vec![(0, then_), (1, else_)],
            Node::While { prelude, body, .. } => vec![(0, prelude), (1, body)],
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                vec![(0, body)]
            }
            Node::Switch { cases, default, .. } => {
                let mut lists: Vec<(usize, &[Node])> = cases
                    .iter()
                    .enumerate()
                    .map(|(slot, case)| (slot, case.body.as_slice()))
                    .collect();
                if let Some(body) = default {
                    lists.push((cases.len(), body.as_slice()));
                }
                lists
            }
            _ => Vec::new(),
        };
        for (slot, inner) in lists {
            path.push((index, slot));
            if let Some(found) = find_once(inner, path, count, landed) {
                return Some(found);
            }
            path.pop();
        }
    }
    None
}

/// Whether `nodes` run nothing but jumps to `label` and tests leading to
/// them: a block around them would only say `break`.
fn only_jumps(nodes: &[Node], label: BlockId) -> bool {
    nodes.iter().all(|node| match node {
        Node::Goto { target, .. } => *target == label,
        Node::If { then_, else_, .. } => only_jumps(then_, label) && only_jumps(else_, label),
        Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. }) => true,
        _ => false,
    })
}

/// The jumps to `label` in `nodes` with only `if` arms around them.
fn arm_jumps(nodes: &[Node], label: BlockId) -> u32 {
    nodes
        .iter()
        .map(|node| match node {
            Node::Goto { target, .. } => u32::from(*target == label),
            Node::If { then_, else_, .. } => arm_jumps(then_, label) + arm_jumps(else_, label),
            _ => 0,
        })
        .sum()
}

/// Whether `nodes` hold a `break` that only `if` arms hold, or a
/// `continue` that no loop does (`in_switch`: inside a switch of the
/// list, where `break` is the switch's own).
pub(crate) fn captures(nodes: &[Node], in_switch: bool) -> bool {
    nodes.iter().any(|node| match node {
        Node::Break { .. } => !in_switch,
        Node::Continue { .. } => true,
        Node::If { then_, else_, .. } => captures(then_, in_switch) || captures(else_, in_switch),
        Node::Switch { cases, default, .. } => {
            cases.iter().any(|case| captures(&case.body, true))
                || default.as_ref().is_some_and(|body| captures(body, true))
        }
        _ => false,
    })
}

/// Make every jump to `label` that only `if` arms hold a `break`.
fn to_breaks(nodes: &mut [Node], label: BlockId) -> u32 {
    let mut made = 0;
    for node in nodes.iter_mut() {
        match node {
            Node::Goto { block, target } if *target == label => {
                *node = Node::Break { block: *block };
                made += 1;
            }
            Node::If { then_, else_, .. } => {
                made += to_breaks(then_, label) + to_breaks(else_, label);
            }
            _ => {}
        }
    }
    made
}

/// Mark the targets of the landings of indirect jumps.
fn landing_targets(nodes: &mut [Node], landed: &mut [bool]) {
    for node in nodes.iter_mut() {
        if let Node::Landing { target, .. } = node
            && let Some(slot) = landed.get_mut(*target as usize)
        {
            *slot = true;
        }
        for_each_list(node, |_, inner| landing_targets(inner, landed));
    }
}

pub(crate) fn count_gotos(nodes: &mut [Node], count: &mut [u32]) {
    for node in nodes.iter_mut() {
        if let Node::Goto { target, .. } = node
            && let Some(slot) = count.get_mut(*target as usize)
        {
            *slot += 1;
        }
        for_each_list(node, |_, inner| count_gotos(inner, count));
    }
}

fn find_inlinable(
    list: &[Node],
    path: &mut Path,
    label_used: &[bool],
    kept: &[bool],
    count: &[u32],
    found: &mut Option<(Path, usize, BlockId)>,
) {
    if found.is_some() || path.len() > MAX_FOLD_DEPTH {
        return;
    }
    for (index, node) in list.iter().enumerate() {
        if let Node::Label(label) = node
            && index > 0
            && label_used.get(*label as usize).copied().unwrap_or(false)
            && !kept.get(*label as usize).copied().unwrap_or(true)
            && count.get(*label as usize) == Some(&1)
            && never_falls_through(&list[..index])
            && never_falls_through(&list[index..])
            && !escapes(&list[index..], true, true)
            && !lands(&list[index..])
            && !jumps_to(&list[index..], *label)
        {
            *found = Some((path.clone(), index, *label));
            return;
        }
        match node {
            Node::If { then_, else_, .. } => {
                for (slot, arm) in [then_, else_].into_iter().enumerate() {
                    path.push((index, slot));
                    find_inlinable(arm, path, label_used, kept, count, found);
                    path.pop();
                }
            }
            Node::While { prelude, body, .. } => {
                for (slot, arm) in [prelude, body].into_iter().enumerate() {
                    path.push((index, slot));
                    find_inlinable(arm, path, label_used, kept, count, found);
                    path.pop();
                }
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                path.push((index, 0));
                find_inlinable(body, path, label_used, kept, count, found);
                path.pop();
            }
            _ => {}
        }
        if found.is_some() {
            return;
        }
    }
}

/// Whether a list holds a `goto` to `label`.
pub(crate) fn jumps_to(nodes: &[Node], label: BlockId) -> bool {
    nodes.iter().any(|node| match node {
        Node::Goto { target, .. } => *target == label,
        Node::If { then_, else_, .. } => jumps_to(then_, label) || jumps_to(else_, label),
        Node::While { prelude, body, .. } => jumps_to(prelude, label) || jumps_to(body, label),
        Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
            jumps_to(body, label)
        }
        Node::Switch { cases, default, .. } => {
            cases.iter().any(|case| jumps_to(&case.body, label))
                || default.as_ref().is_some_and(|body| jumps_to(body, label))
        }
        _ => false,
    })
}

/// Where the `goto` to `label` stands.
pub(crate) fn find_goto(list: &[Node], path: &mut Path, label: BlockId) -> Option<(Path, usize)> {
    for (index, node) in list.iter().enumerate() {
        if matches!(node, Node::Goto { target, .. } if *target == label) {
            return Some((path.clone(), index));
        }
        let lists: Vec<(usize, &[Node])> = match node {
            Node::If { then_, else_, .. } => vec![(0, then_), (1, else_)],
            Node::While { prelude, body, .. } => vec![(0, prelude), (1, body)],
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                vec![(0, body)]
            }
            Node::Switch { cases, default, .. } => {
                let mut lists: Vec<(usize, &[Node])> = cases
                    .iter()
                    .enumerate()
                    .map(|(slot, case)| (slot, case.body.as_slice()))
                    .collect();
                if let Some(body) = default {
                    lists.push((cases.len(), body.as_slice()));
                }
                lists
            }
            _ => Vec::new(),
        };
        for (slot, inner) in lists {
            path.push((index, slot));
            if let Some(found) = find_goto(inner, path, label) {
                return Some(found);
            }
            path.pop();
        }
    }
    None
}

/// Deepest list `fold_forward_jumps` rewrites.
pub(crate) const MAX_FOLD_DEPTH: usize = 64;

/// Mark the targets of every `goto` of the tree.
pub(crate) fn goto_targets(nodes: &mut [Node], named: &mut [bool]) {
    for node in nodes.iter_mut() {
        if let Node::Goto { target, .. } = node
            && let Some(slot) = named.get_mut(*target as usize)
        {
            *slot = true;
        }
        for_each_list(node, |_, inner| goto_targets(inner, named));
    }
}

const NO_BLOCK: BlockId = BlockId::MAX;

/// What the arms of the tree print as, for `joined_tests`.
struct Printed<'a> {
    label_used: &'a [bool],
    silent: &'a Silent<'a>,
    folds: &'a Folds<'a>,
    rides: &'a Rides<'a>,
    repeats: Repeats,
}

/// The statements and tests of a tree met so far, and how many of them were
/// met before: lines the text prints again.
#[derive(Default)]
struct Repeats {
    seen: std::cell::RefCell<Vec<u64>>,
    again: std::cell::Cell<u32>,
}

impl Repeats {
    fn meet(&self, node: &Node) {
        // (A value and a block may have the same number.)
        let key = match node {
            Node::Stmt(Stmt::Effect { value, .. } | Stmt::Assign { value, .. }) => value * 2,
            Node::If { block, .. } | Node::Switch { block, .. } => block * 2 + 1,
            _ => return,
        };
        let mut seen = self.seen.borrow_mut();
        let (word, bit) = (key as usize / 64, 1 << (key % 64));
        if seen.len() <= word {
            seen.resize(word + 1, 0);
        }
        if seen[word] & bit != 0 {
            self.again.set(self.again.get() + 1);
        }
        seen[word] |= bit;
    }
}

impl Arms for Printed<'_> {
    fn named(&self, label: BlockId) -> bool {
        label & COPY_MARK == 0 && self.label_used.get(label as usize).copied().unwrap_or(true)
    }

    fn silent(&self, statement: &Stmt) -> bool {
        match statement {
            Stmt::MemJoin { .. } | Stmt::HiddenSave { .. } => true,
            Stmt::Effect { value, .. } => (self.silent)(*value),
            _ => false,
        }
    }

    fn folds(&self, statement: &Stmt) -> bool {
        (self.folds)(statement)
    }

    fn rides(&self, statement: &Stmt, cond: &Cond) -> bool {
        (self.rides)(statement, cond)
    }

    fn same_operand(&self, a: ValueId, b: ValueId) -> bool {
        a == b
    }
}

/// An arm: where its list ends, which no other list shares, and how many
/// nodes it holds (it may be the rest of a list).
type Arm = (*const Node, usize);

fn arm(list: &[Node]) -> Arm {
    (list.as_ptr_range().end, list.len())
}

/// The arms the text leaves out, each with the one printed in its place
/// and about the lines it would print.
fn left_out(arms: &Printed, list: &[Node], depth: usize, found: &mut Vec<(Arm, Arm, u32)>) {
    if depth > MAX_FOLD_DEPTH {
        return;
    }
    let mut index = 0;
    while index < list.len() {
        let node = &list[index];
        index += 1;
        match node {
            Node::If {
                block,
                cond,
                then_,
                else_,
            } => {
                let mut joined = Joined::one(*block, *cond, then_, else_);
                index = arms.absorb_following(&mut joined, list, index);
                for copy in joined.dropped {
                    if copy.is_empty() {
                        continue;
                    }
                    if arms.copy_of(copy, joined.then_) {
                        found.push((arm(copy), arm(joined.then_), cost(copy)));
                    } else if arms.copy_of(copy, joined.else_) {
                        found.push((arm(copy), arm(joined.else_), cost(copy)));
                    }
                }
                left_out(arms, joined.then_, depth + 1, found);
                left_out(arms, joined.else_, depth + 1, found);
            }
            Node::While { prelude, body, .. } => {
                left_out(arms, prelude, depth + 1, found);
                left_out(arms, body, depth + 1, found);
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                left_out(arms, body, depth + 1, found)
            }
            Node::Switch { cases, default, .. } => {
                for case in cases {
                    left_out(arms, &case.body, depth + 1, found);
                }
                if let Some(body) = default {
                    left_out(arms, body, depth + 1, found);
                }
            }
            _ => {}
        }
    }
}

/// The lines the text prints for a tree, as far as the tree tells: the arms
/// printed once for several tests count once, a statement alone in an `if`
/// stands on its line, and what the text leaves out counts none. A label
/// counts none either: it comes with the `goto`s to it, which the caller
/// counts.
pub(crate) fn text_cost(nodes: &[Node], label_used: &[bool], lines: &Lines) -> u32 {
    text_costs(nodes, label_used, lines).0
}

/// [`text_cost`], and how many of those lines the text prints a second time.
pub(crate) fn text_costs(nodes: &[Node], label_used: &[bool], lines: &Lines) -> (u32, u32) {
    let silent = lines.silent;
    let arms = Printed {
        label_used,
        silent,
        folds: lines.folds,
        rides: lines.rides,
        repeats: Repeats::default(),
    };
    let cost = list_cost(&arms, lines, nodes, 0);
    (cost, arms.repeats.again.get())
}

fn list_cost(arms: &Printed, lines_of: &Lines, list: &[Node], depth: usize) -> u32 {
    if depth > MAX_FOLD_DEPTH {
        return cost(list);
    }
    let of = |inner: &[Node]| list_cost(arms, lines_of, inner, depth + 1);
    let mut lines = 0;
    let mut index = 0;
    while index < list.len() {
        let node = &list[index];
        index += 1;
        if !matches!(node, Node::Stmt(statement) if arms.silent(statement)) {
            arms.repeats.meet(node);
        }
        lines += match node {
            Node::If {
                block,
                cond,
                then_,
                else_,
            } => {
                let mut joined = Joined::one(*block, *cond, then_, else_);
                index = arms.absorb_following(&mut joined, list, index);
                let (then_, else_) = if joined.then_.iter().any(counts) {
                    (joined.then_, joined.else_)
                } else {
                    (joined.else_, joined.then_)
                };
                // Beside an arm that leaves, the other one prints without an
                // `else`.
                let flat = arms.leaves(then_) || arms.leaves(else_);
                let (then_, else_) = if arms.leaves(then_) || !flat {
                    (then_, else_)
                } else {
                    (else_, then_)
                };
                let first = of(then_);
                match of(else_) {
                    0 if first <= 1 => 1,
                    0 => 2 + first,
                    second if flat && first <= 1 => 1 + second,
                    second if flat => 2 + first + second,
                    // `} else if (c) {`.
                    second if lone_if(else_) => 1 + first + second.max(3),
                    second => 3 + first + second,
                }
            }
            Node::Stmt(Stmt::Effect { value, .. }) => u32::from(!(arms.silent)(*value)),
            // `return value;`.
            Node::Stmt(statement @ (Stmt::Copy { .. } | Stmt::Assign { .. }))
                if left_by(arms, &list[index..])
                    .is_some_and(|block| (lines_of.returned)(statement, block)) =>
            {
                0
            }
            Node::While { prelude, body, .. } => 2 + of(prelude) + of(body),
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                2 + of(body)
            }
            Node::Switch { cases, default, .. } => {
                let bodies = cases.iter().map(|case| 1 + of(&case.body)).sum::<u32>();
                2 + bodies + default.as_ref().map_or(0, |body| 1 + of(body))
            }
            other => cost_of(other),
        };
    }
    lines
}

/// The block whose exit is the first thing a list prints.
fn left_by(arms: &Printed, list: &[Node]) -> Option<BlockId> {
    let first = list.iter().find(|node| match node {
        Node::Stmt(statement) => !arms.silent(statement),
        Node::Label(block) => arms.label_used.get(*block as usize) != Some(&false),
        _ => true,
    });
    match first {
        Some(Node::Exit { block }) => Some(*block),
        _ => None,
    }
}

/// How deep the constructs of a tree nest.
pub(crate) fn nesting(nodes: &[Node]) -> usize {
    let of = |lists: &[&[Node]]| lists.iter().map(|list| nesting(list)).max();
    let inner = nodes.iter().filter_map(|node| match node {
        // `else if` stands no deeper than its `if`.
        Node::If { then_, else_, .. } if lone_if(else_) => {
            Some(nesting(then_).max(nesting(else_).saturating_sub(1)))
        }
        Node::If { then_, else_, .. } => of(&[then_, else_]),
        Node::While { prelude, body, .. } => of(&[prelude, body]),
        Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => of(&[body]),
        Node::Switch { cases, default, .. } => cases
            .iter()
            .map(|case| nesting(&case.body))
            .chain(default.as_deref().map(nesting))
            .max(),
        _ => None,
    });
    inner.max().map_or(0, |depth| depth + 1)
}

/// Whether an `if` is all a list prints.
pub(super) fn lone_if(list: &[Node]) -> bool {
    let mut shown = list.iter().filter(|node| counts(node));
    matches!((shown.next(), shown.next()), (Some(Node::If { .. }), None))
}

/// The copies of the tree, with those the text leaves out led to the ones
/// it prints.
fn sites(nodes: &[Node], label_used: &[bool], chains: &Chains) -> Vec<Site> {
    let arms = Printed {
        label_used,
        silent: chains.silent,
        folds: chains.folds,
        rides: chains.rides,
        repeats: Repeats::default(),
    };
    let mut left = Vec::new();
    left_out(&arms, nodes, 0, &mut left);
    let mut walk = Walk {
        label_used,
        sites: Vec::new(),
        path: Vec::new(),
        lists: 0,
        order: 0,
        ranges: HashMap::new(),
    };
    let function = Scope {
        steps: 0,
        number: 0,
    };
    walk.list(nodes, NO_BLOCK, None, function, function);
    let Walk {
        mut sites, ranges, ..
    } = walk;
    // The sites of an arm: those of its list from the arm's first node on.
    let of_arm = |(end, count): Arm, sites: &[Site]| -> Option<Vec<usize>> {
        let list = ranges.get(&end)?;
        let first = list.nodes.checked_sub(count)?;
        let holds = |at: &usize| {
            let site = &sites[*at];
            site.path
                .get(list.steps)
                .map_or(site.index, |&(index, _)| index)
                >= first
        };
        Some(list.sites.clone().filter(holds).collect())
    };
    // The copies of one block in both arms, in order.
    for (copy, printed, _) in left {
        let (Some(copy), Some(printed)) = (of_arm(copy, &sites), of_arm(printed, &sites)) else {
            continue;
        };
        let mut places: HashMap<BlockId, Vec<usize>> = HashMap::new();
        for at in printed.into_iter().rev() {
            places.entry(sites[at].block).or_default().push(at);
        }
        for at in copy {
            match places.get_mut(&sites[at].block).and_then(Vec::pop) {
                Some(place) => sites[at].printed_at = Some(place),
                None => sites[at].replaceable = false,
            }
        }
    }
    sites
}

/// The walk that finds the copies.
struct Walk<'a> {
    label_used: &'a [bool],
    sites: Vec<Site>,
    path: Path,
    /// Lists met.
    lists: usize,
    order: usize,
    /// Each list, by where it ends.
    ranges: HashMap<*const Node, Listed>,
}

/// A list walked: its sites, how many nodes it holds, and how much of a
/// path leads to it.
struct Listed {
    sites: std::ops::Range<usize>,
    nodes: usize,
    steps: usize,
}

impl Walk<'_> {
    fn list(
        &mut self,
        list: &[Node],
        from: BlockId,
        after: Option<After>,
        in_loop: Scope,
        in_break: Scope,
    ) {
        if self.sites.len() >= MAX_SITES || list.is_empty() {
            return;
        }
        self.lists += 1;
        let number = self.lists;
        let first = self.sites.len();
        // Where falling out of each node leads: the next node that runs
        // something, else where the list leads.
        let mut next = after;
        let mut leads = vec![None; list.len()];
        for (index, node) in list.iter().enumerate().rev() {
            leads[index] = next;
            if !matches!(node, Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. })) {
                next = Some((number, index));
            }
        }
        // From the end: what a list costs, whether it lands or jumps out.
        let mut costs = vec![0; list.len()];
        let (mut total, mut out, mut landing, mut names) = (0, list.len(), list.len(), 0);
        for (index, node) in list.iter().enumerate().rev() {
            let one = std::slice::from_ref(node);
            total += cost(one);
            costs[index] = total;
            if out == list.len() && escapes(one, true, true) {
                out = index;
            }
            if landing == list.len() && lands(one) {
                landing = index;
            }
            if names == 0 && names_labels(one, self.label_used) {
                names = index + 1;
            }
        }
        // (A list with none of them has the index past its end.)
        let last = |at: usize, index: usize| at < list.len() && at >= index;
        let leaves = leaves(list);
        let mut from = from;
        for (index, node) in list.iter().enumerate() {
            self.order += 1;
            if let Node::Label(label) = node {
                let marked = *label & COPY_MARK != 0;
                let block = *label & !COPY_MARK;
                let named = !marked && self.label_used.get(block as usize).copied().unwrap_or(true);
                // A named label is where jumps already go: copies of what
                // follows it may jump there too, and it stays.
                if !last(landing, index)
                    && (leaves || after.is_some())
                    && (named || names <= index)
                    && costs[index] >= MIN_CHAIN_COST
                    && self.sites.len() < MAX_SITES
                {
                    self.sites.push(Site {
                        path: self.path.clone(),
                        index,
                        block,
                        depth: self.path.len(),
                        from: if from == NO_BLOCK { block } else { from },
                        cost: costs[index],
                        replaceable: !named,
                        keepable: !marked,
                        named,
                        order: self.order,
                        after: if leaves { None } else { after },
                        in_loop,
                        in_break,
                        jumps_out: last(out, index),
                        printed_at: None,
                    });
                }
                from = block;
                continue;
            }
            let steps = self.path.len() + 1;
            let number = self.order;
            let own = Scope { steps, number };
            match node {
                Node::If {
                    block,
                    then_,
                    else_,
                    ..
                } => {
                    for (slot, arm) in [then_, else_].into_iter().enumerate() {
                        self.path.push((index, slot));
                        self.list(arm, *block, leads[index], in_loop, in_break);
                        self.path.pop();
                    }
                    from = *block;
                }
                Node::While {
                    header,
                    prelude,
                    body,
                    ..
                } => {
                    for (slot, arm) in [prelude, body].into_iter().enumerate() {
                        self.path.push((index, slot));
                        self.list(arm, *header, None, own, own);
                        self.path.pop();
                    }
                    from = *header;
                }
                Node::DoWhile {
                    latch: block, body, ..
                }
                | Node::Loop {
                    header: block,
                    body,
                } => {
                    // Off the end of the body: the test, or the start.
                    self.path.push((index, 0));
                    self.list(body, *block, Some((number, usize::MAX)), own, own);
                    self.path.pop();
                    from = *block;
                }
                Node::Switch {
                    block,
                    cases,
                    default,
                    ..
                } => {
                    let bodies = cases
                        .iter()
                        .map(|case| case.body.as_slice())
                        .chain(default.as_deref());
                    for (slot, body) in bodies.enumerate() {
                        self.path.push((index, slot));
                        self.list(body, *block, None, in_loop, own);
                        self.path.pop();
                    }
                    from = *block;
                }
                _ => {}
            }
        }
        let listed = Listed {
            sites: first..self.sites.len(),
            nodes: list.len(),
            steps: self.path.len(),
        };
        self.ranges.insert(arm(list).0, listed);
    }
}

/// The groups of equal copies worth merging.
fn groups(nodes: &[Node], sites: &[Site], chains: &Chains, crowded: bool) -> Vec<Group> {
    let mut by_block: HashMap<BlockId, Vec<usize>> = HashMap::new();
    for (at, site) in sites.iter().enumerate() {
        by_block.entry(site.block).or_default().push(at);
    }
    let mut blocks: Vec<Vec<usize>> = by_block
        .into_values()
        .filter(|places| places.len() > 1)
        .collect();
    blocks.sort_unstable();
    let rest = |at: usize| &list_at(nodes, &sites[at].path)[sites[at].index + 1..];
    let mut found = Vec::new();
    for mut places in blocks {
        while places.len() > 1 {
            let first = places[0];
            let code = rest(first);
            let (group, others): (Vec<usize>, Vec<usize>) =
                places.into_iter().partition(|&other| {
                    other == first
                        || (sites[other].after == sites[first].after
                            && (!sites[first].jumps_out
                                || (sites[other].in_loop == sites[first].in_loop
                                    && sites[other].in_break == sites[first].in_break))
                            && same_code(rest(other), code))
                });
            places = others;
            if group.len() > 1 {
                found.extend(group_of(sites, &group, code, chains, crowded));
            }
        }
    }
    found
}

/// Which copy of a group to keep and which to replace, where that pays.
fn group_of(
    sites: &[Site],
    group: &[usize],
    code: &[Node],
    chains: &Chains,
    crowded: bool,
) -> Option<Group> {
    // Where the text prints each copy.
    let printed = |mut at: usize| {
        for _ in 0..MAX_FOLD_DEPTH {
            match sites[at].printed_at {
                Some(place) => at = place,
                None => return at,
            }
        }
        at
    };
    let (real, copies): (Vec<usize>, Vec<usize>) = group.iter().partition(|&&at| printed(at) == at);
    // Keep the copy jumps already name, else the least nested copy, then
    // the last printed.
    let keep = real
        .iter()
        .copied()
        .filter(|&at| sites[at].keepable)
        .min_by_key(|&at| {
            let site = &sites[at];
            (!site.named, site.depth, std::cmp::Reverse(site.order))
        })?;
    let within = |at: usize| {
        let steps = sites[keep].in_loop.steps;
        steps == 0
            || (sites[at].path.len() >= steps
                && sites[at].path[..steps - 1] == sites[keep].path[..steps - 1]
                && sites[at].path[steps - 1].0 == sites[keep].path[steps - 1].0)
    };
    let mut replaced: Vec<usize> = Vec::new();
    let mut left = Vec::new();
    let mut count = 0;
    for &at in &real {
        let own: Vec<usize> = copies
            .iter()
            .copied()
            .filter(|&copy| printed(copy) == at)
            .collect();
        if at == keep {
            left = own;
            continue;
        }
        // The arms the text prints once are replaced together, and no two
        // replaced copies hold one another.
        let all: Vec<usize> = [at].into_iter().chain(own).collect();
        let apart = |&copy: &usize| {
            sites[copy].replaceable
                && within(copy)
                && replaced.iter().chain([&keep]).all(|&other| {
                    !inside(&sites[copy], &sites[other]) && !inside(&sites[other], &sites[copy])
                })
        };
        if all.iter().all(apart) {
            replaced.extend(all);
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    let jumps = count as i64;
    // Each replaced copy becomes one line; a new label is one more.
    let label = i64::from(!sites[keep].named);
    let cost = i64::from(sites[keep].cost);
    let saving = jumps * (cost - 1) - label;
    let long = !crowded
        && sites[keep].after.is_none()
        && !sites[keep].jumps_out
        && cost >= i64::from(MIN_MERGED_COST)
        && saving >= MIN_SAVING_PER_GOTO * jumps
        && (label == 0 || replaced.len() >= 2);
    // What an exit's value and a check the text leaves out cost is no
    // printed line.
    let printed = i64::from(printed_cost(code, chains.silent));
    let least = if count + 1 >= MIN_CHAIN_COPIES {
        MIN_CHAIN_COST
    } else {
        MIN_SHARED_COST
    };
    let short = chains.enabled && printed >= i64::from(least) && jumps * (printed - 1) - label > 0;
    (long || short).then_some(Group {
        keep,
        replaced,
        left,
        saving,
        long,
    })
}

/// Whether two node lists run the same: equal once the labels and memory
/// joins are left out (a label only names a place; a memory join prints
/// nothing and changes no state, it only names the memory there).
pub(crate) fn same_code(a: &[Node], b: &[Node]) -> bool {
    let kept = |node: &&Node| !matches!(node, Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. }));
    let mut a = a.iter().filter(kept);
    let mut b = b.iter().filter(kept);
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) => {
                let same = match (x, y) {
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
                    ) => p == q && c == d && same_code(t, u) && same_code(e, f),
                    (
                        Node::While {
                            header: p,
                            prelude: r,
                            cond: c,
                            body: t,
                        },
                        Node::While {
                            header: q,
                            prelude: s,
                            cond: d,
                            body: u,
                        },
                    ) => p == q && c == d && same_code(r, s) && same_code(t, u),
                    (
                        Node::DoWhile {
                            latch: p,
                            body: t,
                            cond: c,
                        },
                        Node::DoWhile {
                            latch: q,
                            body: u,
                            cond: d,
                        },
                    ) => p == q && c == d && same_code(t, u),
                    (Node::Loop { header: p, body: t }, Node::Loop { header: q, body: u }) => {
                        p == q && same_code(t, u)
                    }
                    (x, y) => x == y,
                };
                if !same {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

/// Whether the copy of `inner` lies within the copy of `outer`: its list
/// is a list of a node at or after the start of `outer`, or the same list
/// from a later index.
fn inside(inner: &Site, outer: &Site) -> bool {
    let depth = outer.path.len();
    if inner.path.len() < depth || inner.path[..depth] != outer.path[..] {
        return false;
    }
    match inner.path.get(depth) {
        None => inner.index >= outer.index,
        Some(&(index, _)) => index >= outer.index,
    }
}

pub(crate) fn list_at<'a>(nodes: &'a [Node], path: &[(usize, usize)]) -> &'a [Node] {
    let mut list = nodes;
    for &(index, slot) in path {
        list = match &list[index] {
            Node::If { then_, else_, .. } => {
                if slot == 0 {
                    then_
                } else {
                    else_
                }
            }
            Node::While { prelude, body, .. } => {
                if slot == 0 {
                    prelude
                } else {
                    body
                }
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => body,
            Node::Switch { cases, default, .. } => match cases.get(slot) {
                Some(case) => &case.body,
                None => default.as_deref().expect("a path names the default"),
            },
            _ => unreachable!("a path names a node with lists"),
        };
    }
    list
}

pub(crate) fn list_at_mut<'a>(
    nodes: &'a mut Vec<Node>,
    path: &[(usize, usize)],
) -> &'a mut Vec<Node> {
    let mut list = nodes;
    for &(index, slot) in path {
        list = match &mut list[index] {
            Node::If { then_, else_, .. } => {
                if slot == 0 {
                    then_
                } else {
                    else_
                }
            }
            Node::While { prelude, body, .. } => {
                if slot == 0 {
                    prelude
                } else {
                    body
                }
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => body,
            Node::Switch { cases, default, .. } => {
                if slot < cases.len() {
                    &mut cases[slot].body
                } else {
                    default.as_mut().expect("a path names the default")
                }
            }
            _ => unreachable!("a path names a node with lists"),
        };
    }
    list
}

/// Mark every `Label(block)` as a copy's.
fn mark_labels(list: &mut [Node], block: BlockId) {
    for node in list {
        if matches!(node, Node::Label(label) if *label == block) {
            *node = Node::Label(block | COPY_MARK);
        }
        for_each_list(node, |_, inner| mark_labels(inner, block));
    }
}

fn unmark_copies(list: &mut Vec<Node>, label_used: &[bool]) {
    for node in list.iter_mut() {
        for_each_list(node, |_, inner| unmark_copies(inner, label_used));
    }
    // A copy of a block whose label a jump of the layout names keeps its
    // mark: it may become a jump to that label, never the kept copy, and
    // the marks left are removed after the merges.
    for node in list.iter_mut() {
        if let Node::Label(block) = node
            && *block & COPY_MARK != 0
            && !label_used
                .get((*block & !COPY_MARK) as usize)
                .copied()
                .unwrap_or(true)
        {
            *block &= !COPY_MARK;
        }
    }
}

/// Remove the labels still marked as copies.
fn drop_marks(list: &mut Vec<Node>) {
    for node in list.iter_mut() {
        for_each_list(node, drop_marks_in);
    }
    list.retain(|node| !matches!(node, Node::Label(block) if *block & COPY_MARK != 0));
}

fn drop_marks_in(_: usize, list: &mut Vec<Node>) {
    drop_marks(list);
}

/// Remove the labels of copied blocks that no jump names.
fn strip_unused_labels(list: &mut Vec<Node>, label_used: &[bool], copied: &[bool]) {
    for node in list.iter_mut() {
        for_each_list(node, |_, inner| {
            strip_unused_labels(inner, label_used, copied)
        });
    }
    list.retain(|node| match node {
        Node::Label(block) => {
            let slot = *block as usize;
            label_used.get(slot).copied().unwrap_or(true)
                || !copied.get(slot).copied().unwrap_or(false)
        }
        _ => true,
    });
}

pub(crate) fn for_each_list(node: &mut Node, mut visit: impl FnMut(usize, &mut Vec<Node>)) {
    match node {
        Node::If { then_, else_, .. } => {
            visit(0, then_);
            visit(1, else_);
        }
        Node::While { prelude, body, .. } => {
            visit(0, prelude);
            visit(1, body);
        }
        Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
            visit(0, body)
        }
        Node::Switch { cases, default, .. } => {
            let count = cases.len();
            for (slot, case) in cases.iter_mut().enumerate() {
                visit(slot, &mut case.body);
            }
            if let Some(body) = default {
                visit(count, body);
            }
        }
        _ => {}
    }
}

/// Whether control never runs past the end of a node list (as
/// `emit::never_falls_through`).
pub(crate) fn never_falls_through(nodes: &[Node]) -> bool {
    let last = nodes.iter().rev().find(|node| {
        !matches!(
            node,
            Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. })
        )
    });
    match last {
        Some(Node::Exit { .. } | Node::Goto { .. }) => true,
        Some(Node::If { then_, else_, .. }) => {
            never_falls_through(then_) && never_falls_through(else_)
        }
        Some(Node::Loop { body, .. }) => !breaks(body),
        Some(Node::Once { body }) => never_falls_through(body) && !breaks(body),
        _ => false,
    }
}

/// The same where a `break` or `continue` at the end counts too: control
/// goes where that leads, not off the end.
pub(crate) fn leaves(nodes: &[Node]) -> bool {
    let last = nodes
        .iter()
        .rfind(|node| !matches!(node, Node::Stmt(Stmt::MemJoin { .. })));
    match last {
        Some(Node::Break { .. } | Node::Continue { .. }) => true,
        Some(Node::If { then_, else_, .. }) => leaves(then_) && leaves(else_),
        _ => never_falls_through(nodes),
    }
}

/// Whether a `while (true)` body holds a `break` of its own loop.
fn breaks(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Break { .. } => true,
        Node::If { then_, else_, .. } => breaks(then_) || breaks(else_),
        _ => false,
    })
}

/// Whether a list holds a `break` or `continue` that leaves it (`breaks`,
/// `continues`: such a jump at the top of the list would).
pub(crate) fn escapes(nodes: &[Node], breaks: bool, continues: bool) -> bool {
    nodes.iter().any(|node| match node {
        Node::Break { .. } => breaks,
        Node::Continue { .. } => continues,
        Node::If { then_, else_, .. } => {
            escapes(then_, breaks, continues) || escapes(else_, breaks, continues)
        }
        // `do { } while (0)` takes a `continue` as a loop does.
        Node::Switch { cases, default, .. } => {
            cases
                .iter()
                .any(|case| escapes(&case.body, false, continues))
                || default
                    .as_ref()
                    .is_some_and(|body| escapes(body, false, continues))
        }
        _ => false,
    })
}

/// Whether a list holds a label some jump names.
pub(crate) fn names_labels(nodes: &[Node], label_used: &[bool]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Label(block) => {
            *block & COPY_MARK == 0 && label_used.get(*block as usize).copied().unwrap_or(true)
        }
        Node::If { then_, else_, .. } => {
            names_labels(then_, label_used) || names_labels(else_, label_used)
        }
        Node::While { prelude, body, .. } => {
            names_labels(prelude, label_used) || names_labels(body, label_used)
        }
        Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
            names_labels(body, label_used)
        }
        Node::Switch { cases, default, .. } => {
            cases
                .iter()
                .any(|case| names_labels(&case.body, label_used))
                || default
                    .as_ref()
                    .is_some_and(|body| names_labels(body, label_used))
        }
        _ => false,
    })
}

/// About the lines a list prints.
pub(crate) fn cost(nodes: &[Node]) -> u32 {
    nodes.iter().map(cost_of).sum()
}

/// Whether [`cost_of`] is not 0.
fn counts(node: &Node) -> bool {
    !matches!(
        node,
        Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. })
    )
}

fn cost_of(node: &Node) -> u32 {
    if !counts(node) {
        return 0;
    }
    match node {
        Node::If { then_, else_, .. } => {
            match (cost(then_), cost(else_)) {
                // `if (c) statement;`
                (0 | 1, 0) => 1,
                (then_, 0) => 1 + then_,
                (then_, else_) => 2 + then_ + else_,
            }
        }
        Node::While { prelude, body, .. } => 2 + cost(prelude) + cost(body),
        Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
            2 + cost(body)
        }
        Node::Switch { cases, default, .. } => {
            let bodies = cases.iter().map(|case| 1 + cost(&case.body)).sum::<u32>();
            2 + bodies + default.as_ref().map_or(0, |body| 1 + cost(body))
        }
        _ => 1,
    }
}

/// Whether an effect prints nothing (a stack-cookie check the text leaves
/// out).
pub(crate) type Silent<'a> = dyn Fn(ValueId) -> bool + 'a;

/// What the text says of statements, for [`text_cost`].
pub(crate) struct Lines<'a> {
    pub silent: &'a Silent<'a>,
    /// Whether a call may print in the test behind it. (`condense` settles
    /// it later.)
    pub folds: &'a Folds<'a>,
    pub rides: &'a Rides<'a>,
    /// Whether the exit of the block, right behind the statement, prints
    /// what the statement assigns in its place: `return value;`.
    pub returned: &'a dyn Fn(&Stmt, BlockId) -> bool,
}

/// Whether a statement is a call the text may print in the `if` after it.
pub(crate) type Folds<'a> = dyn Fn(&Stmt) -> bool + 'a;

/// Whether an assignment may print in the test right behind it (`rides`).
pub(crate) type Rides<'a> = dyn Fn(&Stmt, &Cond) -> bool + 'a;

/// The sharing of short tails of one tree: whether it applies, what decides
/// it, and whether it did anything.
pub(crate) struct Chains<'a> {
    /// Whether short tails are shared at all.
    pub enabled: bool,
    pub silent: &'a Silent<'a>,
    pub folds: &'a Folds<'a>,
    pub rides: &'a Rides<'a>,
    /// Whether a rule only this mode applies changed the tree.
    pub changed: bool,
}

impl<'a> Chains<'a> {
    pub(crate) fn new(silent: &'a Silent<'a>, folds: &'a Folds<'a>, rides: &'a Rides<'a>) -> Self {
        Self {
            enabled: true,
            silent,
            folds,
            rides,
            changed: false,
        }
    }
}

/// The lines a tail prints, as far as the layout can tell: [`cost`] less
/// the effects that print nothing, and less the statement whose value the
/// exit after it returns (`v1 = f(x); return v1;` prints as
/// `return f(x);`), which is counted as folded into it.
pub(crate) fn printed_cost(nodes: &[Node], silent: &Silent) -> u32 {
    let shown = |node: &&Node| match node {
        Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. }) => false,
        Node::Stmt(Stmt::Effect { value, .. }) => !silent(*value),
        _ => true,
    };
    let lines: Vec<&Node> = nodes.iter().filter(shown).collect();
    let folded = match lines.as_slice() {
        [.., Node::Stmt(statement), Node::Exit { .. }] => match statement {
            Stmt::Assign { .. } | Stmt::Copy { .. } | Stmt::Move { .. } => 1,
            Stmt::Effect { binds, .. } => u32::from(!binds.is_empty()),
            _ => 0,
        },
        _ => 0,
    };
    lines
        .iter()
        .map(|node| cost(std::slice::from_ref(*node)))
        .sum::<u32>()
        .saturating_sub(folded)
}

#[cfg(test)]
#[path = "structure_merge_tests.rs"]
mod tests;
