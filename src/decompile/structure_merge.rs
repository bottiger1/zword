//! Shared tails printed once (the readable-structure layer,
//! `PassSet::READABLE_STRUCTURE`, docs/pseudocode-semantics.md "Shared
//! tails").
//!
//! The layout copies a short tail that ends the function wherever it is
//! reached (`emit::Builder::duplicate`). Under the readable-structure layer
//! every copied block starts with its label, which no jump names yet. When
//! two or more places of the tree hold the same node list from a block's
//! label to the end of their sequence, and that list never falls through,
//! the copies run the same statements from the same state: every copy is
//! the same blocks with the same values and variables. One copy is kept
//! (the least nested, then the first) and its label is named; every other
//! copy is replaced by `goto` to it. The text then holds the tail once, as
//! Ghidra prints a shared exit, and the jump runs exactly what the copy did.
//!
//! A tail of at least `MIN_MERGED_COST` lines is shared where each jump
//! saves `MIN_SAVING_PER_GOTO` lines; one printed three times or more (a
//! cleanup chain) where it prints at least `MIN_CHAIN_COST` lines (no
//! check the text leaves out, no value its exit returns) and sharing
//! it saves any.
//!
//! A copy is not replaced when it holds a label some jump names, the
//! landing of an indirect jump, or a `break` or `continue` that leaves it
//! (whose meaning depends on where it stands), or when it is the arm of one
//! of two consecutive `if`s the text prints as one `if (a || b)`.

use super::emit::{Node, Stmt};
use super::hir::{BlockId, ValueId};

/// Set on the block of the label the layout puts at the start of each
/// copied block (`emit::Builder::duplicate_to`, `copy_region`), so that it
/// is told from the label of the block where it is laid out once. Cleared
/// (or the label dropped) before anything else reads the tree.
pub(crate) const COPY_MARK: BlockId = 1 << 31;

/// Printed lines a shared tail must hold for its copies to be replaced by
/// jumps: a shorter one costs about as many lines as the `goto` and the
/// label do.
const MIN_MERGED_COST: u32 = 4;
/// The same for a tail printed three times or more: a cleanup chain, which
/// C code writes once behind a label (`goto fail;`) as often as it repeats
/// it.
const MIN_CHAIN_COST: u32 = 2;
/// Copies of a tail, the kept one included, that make a cleanup chain.
const MIN_CHAIN_COPIES: usize = 3;
/// Jumps of the layout above which a function's tails are not merged.
const MAX_LAYOUT_GOTOS: u32 = 16;
/// Lines each `goto` of a merge must save: a jump the reader follows is
/// worth several lines read twice.
const MIN_SAVING_PER_GOTO: i64 = 6;
/// Merges made per function.
const MAX_MERGES: u32 = 256;
/// Sites compared per function and round.
const MAX_SITES: usize = 4_096;

/// Where a node list stands in the tree: the index of each enclosing node
/// and which of its lists holds the next step.
type Path = Vec<(usize, usize)>;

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
    /// jump of the layout names elsewhere, nor an arm printed once for two
    /// tests (which must stay equal to the other).
    keepable: bool,
    /// Position in the order the text prints the tree.
    order: usize,
}

/// Replace repeated copies of tails by jumps to one of them; returns the
/// number of jumps made. `copied` marks the blocks the layout copied:
/// their unnamed labels are removed afterwards, as the layout before the
/// layer had none.
pub(crate) fn merge_tails(
    nodes: &mut Vec<Node>,
    label_used: &mut [bool],
    tail: &[bool],
    copied: &[bool],
    causes: &mut Vec<(BlockId, BlockId, super::emit::GotoCause)>,
    chains: &mut Chains,
) -> u32 {
    // A copy's label: dropped where a jump of the layout names the block
    // (that label stands where the block is laid out), kept unnamed
    // otherwise.
    unmark_copies(nodes, label_used);
    let mut merged = 0;
    // A function whose layout needs many jumps already reads as a graph of
    // labels; more of them would not make it shorter to read.
    let mut layout_jumps = vec![0u32; label_used.len()];
    count_gotos(nodes, &mut layout_jumps);
    if layout_jumps.iter().sum::<u32>() > MAX_LAYOUT_GOTOS {
        drop_marks(nodes);
        strip_unused_labels(nodes, label_used, copied);
        return 0;
    }
    while merged < MAX_MERGES {
        let mut sites = Vec::new();
        let mut order = 0;
        collect(
            nodes,
            &mut Vec::new(),
            0,
            NO_BLOCK,
            false,
            label_used,
            &mut sites,
            &mut order,
        );
        let Some((keep, replaced, chain)) =
            best_group(nodes, &sites, chains.enabled.then_some(chains.silent))
        else {
            break;
        };
        if chain {
            chains.gotos += replaced.len() as u32;
        }
        let block = sites[keep].block;
        // Every other replaced copy becomes a jump to the kept one; later
        // positions in a list first, so earlier indexes stay valid.
        let mut targets: Vec<&Site> = replaced.iter().map(|&at| &sites[at]).collect();
        targets.sort_by(|a, b| b.order.cmp(&a.order));
        for site in targets {
            let list = list_at_mut(nodes, &site.path);
            list.truncate(site.index);
            list.push(Node::Goto {
                block: site.from,
                target: block,
            });
            causes.push((site.from, block, super::emit::GotoCause::SharedTail));
            merged += 1;
        }
        label_used[block as usize] = true;
        // The kept label is the only one of its block that stays.
        let keep_path = sites[keep].path.clone();
        let keep_index = sites[keep].index;
        remove_labels(
            nodes,
            &mut Vec::new(),
            block,
            Some((&keep_path, keep_index)),
        );
    }
    let _ = tail;
    drop_marks(nodes);
    strip_unused_labels(nodes, label_used, copied);
    merged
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
fn label_after(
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
fn shown(nodes: &[Node]) -> bool {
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
fn captures(nodes: &[Node], in_switch: bool) -> bool {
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

fn count_gotos(nodes: &mut [Node], count: &mut [u32]) {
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
            && !escapes(&list[index..], 0)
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
fn jumps_to(nodes: &[Node], label: BlockId) -> bool {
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
fn find_goto(list: &[Node], path: &mut Path, label: BlockId) -> Option<(Path, usize)> {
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
const MAX_FOLD_DEPTH: usize = 64;

/// Mark the targets of every `goto` of the tree.
fn goto_targets(nodes: &mut [Node], named: &mut [bool]) {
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

#[allow(clippy::too_many_arguments)]
fn collect(
    list: &[Node],
    path: &mut Path,
    depth: usize,
    from: BlockId,
    shared_arm: bool,
    label_used: &[bool],
    sites: &mut Vec<Site>,
    order: &mut usize,
) {
    if sites.len() >= MAX_SITES {
        return;
    }
    let chained = chained_ifs(list);
    let mut from = from;
    for (index, node) in list.iter().enumerate() {
        *order += 1;
        match node {
            Node::Label(label) => {
                let marked = *label & COPY_MARK != 0;
                let block = *label & !COPY_MARK;
                let named = !marked && label_used.get(block as usize).copied().unwrap_or(true);
                let rest = &list[index..];
                // A named label is where jumps already go: copies of what
                // follows it may jump there too, and it stays.
                if never_falls_through(rest)
                    && !escapes(rest, 0)
                    && (named || !names_labels(rest, label_used))
                {
                    let cost = cost(rest);
                    if cost >= MIN_CHAIN_COST {
                        sites.push(Site {
                            path: path.clone(),
                            index,
                            block,
                            depth,
                            from: if from == NO_BLOCK { block } else { from },
                            cost,
                            replaceable: !shared_arm && !named,
                            keepable: !marked && !shared_arm,
                            named,
                            order: *order,
                        });
                    }
                }
                from = block;
            }
            Node::If {
                block,
                then_,
                else_,
                ..
            } => {
                let shared = shared_arm || chained[index];
                for (slot, arm) in [then_, else_].into_iter().enumerate() {
                    path.push((index, slot));
                    collect(
                        arm,
                        path,
                        depth + 1,
                        *block,
                        shared,
                        label_used,
                        sites,
                        order,
                    );
                    path.pop();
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
                    path.push((index, slot));
                    collect(
                        arm,
                        path,
                        depth + 1,
                        *header,
                        shared_arm,
                        label_used,
                        sites,
                        order,
                    );
                    path.pop();
                }
                from = *header;
            }
            Node::DoWhile { latch, body, .. } => {
                path.push((index, 0));
                collect(
                    body,
                    path,
                    depth + 1,
                    *latch,
                    shared_arm,
                    label_used,
                    sites,
                    order,
                );
                path.pop();
                from = *latch;
            }
            Node::Loop { header, body } => {
                path.push((index, 0));
                collect(
                    body,
                    path,
                    depth + 1,
                    *header,
                    shared_arm,
                    label_used,
                    sites,
                    order,
                );
                path.pop();
                from = *header;
            }
            Node::Switch {
                block,
                cases,
                default,
                ..
            } => {
                for (slot, case) in cases.iter().enumerate() {
                    path.push((index, slot));
                    collect(
                        &case.body,
                        path,
                        depth + 1,
                        *block,
                        shared_arm,
                        label_used,
                        sites,
                        order,
                    );
                    path.pop();
                }
                if let Some(body) = default {
                    path.push((index, cases.len()));
                    collect(
                        body,
                        path,
                        depth + 1,
                        *block,
                        shared_arm,
                        label_used,
                        sites,
                        order,
                    );
                    path.pop();
                }
                from = *block;
            }
            _ => {}
        }
    }
}

/// The `if`s of a list whose `then` arm equals that of the next `if`
/// (with nothing printed between and no `else`): the text prints the two
/// as one `if (a || b)`, so their arms are printed once already.
fn chained_ifs(list: &[Node]) -> Vec<bool> {
    let mut chained = vec![false; list.len()];
    let quiet = |node: &Node| {
        matches!(
            node,
            Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. })
        )
    };
    for index in 0..list.len() {
        let Node::If { then_, else_, .. } = &list[index] else {
            continue;
        };
        if !else_.iter().all(quiet) {
            continue;
        }
        let mut next = index + 1;
        while next < list.len() && quiet(&list[next]) {
            next += 1;
        }
        if let Some(Node::If {
            then_: other,
            else_: other_else,
            ..
        }) = list.get(next)
            && other_else.iter().all(quiet)
            && flat(then_)
            && same_arm(then_, other)
        {
            chained[index] = true;
            chained[next] = true;
        }
    }
    chained
}

/// Whether an arm holds only statements and jumps, the arms the text can
/// print once for two tests (`emit_text`'s `same_arm`).
fn flat(arm: &[Node]) -> bool {
    arm.iter().all(|node| {
        matches!(
            node,
            Node::Label(_)
                | Node::Stmt(_)
                | Node::Exit { .. }
                | Node::Break { .. }
                | Node::Continue { .. }
                | Node::Goto { .. }
        )
    })
}

/// Two arms equal once the labels no jump names are left out.
fn same_arm(a: &[Node], b: &[Node]) -> bool {
    let shown = |nodes: &[Node]| -> Vec<Node> {
        nodes
            .iter()
            .filter(|node| !matches!(node, Node::Label(_)))
            .cloned()
            .collect()
    };
    shown(a) == shown(b)
}

/// The site whose copies save the most lines, and the copies to replace.
/// The group of copies whose merge saves the most lines: the copy kept,
/// those replaced, and whether only the cleanup-chain rule allows it.
fn best_group(
    nodes: &[Node],
    sites: &[Site],
    silent: Option<&Silent>,
) -> Option<(usize, Vec<usize>, bool)> {
    let mut best: Option<(i64, usize, Vec<usize>, bool)> = None;
    let mut grouped = vec![false; sites.len()];
    for first in 0..sites.len() {
        if grouped[first] {
            continue;
        }
        let rest = &list_at(nodes, &sites[first].path)[sites[first].index..];
        let mut group = vec![first];
        for other in first + 1..sites.len() {
            if grouped[other] || sites[other].block != sites[first].block {
                continue;
            }
            let other_rest = &list_at(nodes, &sites[other].path)[sites[other].index..];
            if same_code(&other_rest[1..], &rest[1..]) {
                group.push(other);
            }
        }
        for &member in &group {
            grouped[member] = true;
        }
        if group.len() < 2 {
            continue;
        }
        // Keep the copy jumps already name, else the least nested copy,
        // then the first printed.
        let Some(&keep) = group
            .iter()
            .filter(|&&at| sites[at].keepable)
            .min_by_key(|&&at| (!sites[at].named, sites[at].depth, sites[at].order))
        else {
            continue;
        };
        let replaced: Vec<usize> = group
            .iter()
            .copied()
            .filter(|&at| at != keep && sites[at].replaceable)
            .filter(|&at| !inside(&sites[keep], &sites[at]) && !inside(&sites[at], &sites[keep]))
            .collect();
        // No two replaced copies may hold one another.
        let mut disjoint = Vec::new();
        for at in replaced {
            if disjoint.iter().all(|&other: &usize| {
                !inside(&sites[at], &sites[other]) && !inside(&sites[other], &sites[at])
            }) {
                disjoint.push(at);
            }
        }
        if disjoint.is_empty() {
            continue;
        }
        let cost = i64::from(sites[first].cost);
        // Each replaced copy becomes one line; a new label is one more.
        let label = i64::from(!sites[keep].named);
        let saving = disjoint.len() as i64 * (cost - 1) - label;
        // A new label is printed for two jumps at least: one copy is
        // read more easily twice than jumped to once. A cleanup chain is
        // shared however short its tail, where that saves printed lines
        // (an exit's value and a check the text leaves out are no lines).
        let chain = silent.is_some_and(|silent| {
            let printed = i64::from(printed_cost(&rest[1..], silent));
            disjoint.len() + 1 >= MIN_CHAIN_COPIES
                && printed >= i64::from(MIN_CHAIN_COST)
                && disjoint.len() as i64 * (printed - 1) - label > 0
        });
        let long = cost >= i64::from(MIN_MERGED_COST)
            && saving >= MIN_SAVING_PER_GOTO * disjoint.len() as i64;
        if saving <= 0 || (label > 0 && disjoint.len() < 2) || !(chain || long) {
            continue;
        }
        if best
            .as_ref()
            .is_none_or(|(best_saving, ..)| saving > *best_saving)
        {
            best = Some((saving, keep, disjoint, !long));
        }
    }
    best.map(|(_, keep, replaced, chain)| (keep, replaced, chain))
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

fn list_at<'a>(nodes: &'a [Node], path: &[(usize, usize)]) -> &'a [Node] {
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

fn list_at_mut<'a>(nodes: &'a mut Vec<Node>, path: &[(usize, usize)]) -> &'a mut Vec<Node> {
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

/// Remove every `Label(block)` but the one at `keep`.
fn remove_labels(
    list: &mut Vec<Node>,
    path: &mut Path,
    block: BlockId,
    keep: Option<(&Path, usize)>,
) {
    for (index, node) in list.iter_mut().enumerate() {
        for_each_list(node, |slot, inner| {
            path.push((index, slot));
            remove_labels(inner, path, block, keep);
            path.pop();
        });
    }
    let here = keep
        .filter(|(keep_path, _)| **keep_path == *path)
        .map(|(_, at)| at);
    let mut index = 0;
    list.retain(|node| {
        let at = index;
        index += 1;
        !matches!(node, Node::Label(label) if *label == block && here != Some(at))
    });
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

fn for_each_list(node: &mut Node, mut visit: impl FnMut(usize, &mut Vec<Node>)) {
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

/// Whether a `while (true)` body holds a `break` of its own loop.
fn breaks(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Break { .. } => true,
        Node::If { then_, else_, .. } => breaks(then_) || breaks(else_),
        _ => false,
    })
}

/// Whether a list holds a `break` or `continue` that leaves it (`loops` is
/// the number of loops of the list that enclose the node), or the landing
/// of an indirect jump.
fn escapes(nodes: &[Node], loops: usize) -> bool {
    nodes.iter().any(|node| match node {
        Node::Break { .. } | Node::Continue { .. } => loops == 0,
        Node::Landing { .. } | Node::Switch { .. } => true,
        Node::If { then_, else_, .. } => escapes(then_, loops) || escapes(else_, loops),
        Node::While { prelude, body, .. } => {
            escapes(prelude, loops + 1) || escapes(body, loops + 1)
        }
        Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
            escapes(body, loops + 1)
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
        _ => false,
    })
}

/// About the lines a list prints.
pub(crate) fn cost(nodes: &[Node]) -> u32 {
    nodes
        .iter()
        .map(|node| match node {
            Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. }) => 0,
            Node::If { then_, else_, .. } => {
                let else_cost = cost(else_);
                1 + cost(then_) + if else_cost > 0 { 1 + else_cost } else { 0 }
            }
            Node::While { prelude, body, .. } => 2 + cost(prelude) + cost(body),
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                2 + cost(body)
            }
            _ => 1,
        })
        .sum()
}

/// Whether an effect prints nothing (a stack-cookie check the text leaves
/// out).
pub(crate) type Silent<'a> = dyn Fn(ValueId) -> bool + 'a;

/// The cleanup-chain merges of one tree: whether they apply, what decides
/// them, and the jumps they made.
pub(crate) struct Chains<'a> {
    /// Whether the cleanup-chain rule applies at all.
    pub enabled: bool,
    pub silent: &'a Silent<'a>,
    pub gotos: u32,
}

impl<'a> Chains<'a> {
    pub(crate) fn new(silent: &'a Silent<'a>) -> Self {
        Self {
            enabled: true,
            silent,
            gotos: 0,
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
