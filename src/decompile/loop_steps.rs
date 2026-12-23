//! Loop steps computed where the loop tests them.
//!
//! A compiler steps an induction variable wherever its register allocator
//! liked, often at the top of the body (`lea rax, [rbx+0x10]` early, the
//! compare at the end). In SSA the step is a value `next = p + c` of the
//! header's join `p = phi(init, next)`. Where `next` is defined, `p` is
//! often still read by the rest of the body, so the two cannot share a
//! variable and the text copies `v2 = v3` on the back edge, which forces
//! `while (true)`.
//!
//! [`sink_steps`] moves such a step down to the latch: just before its
//! first reader there, or to the end of the latch's body. The step is a
//! pure addition or subtraction, so where it is computed changes nothing
//! but which values are live at the same time: the join and its step can
//! then share a variable (`emit::coalesce`, which decides that from the
//! liveness it computes itself), printed as `p = p + c` at the latch.
//!
//! [`narrow_joins`] runs first: a counter of 32 bits is a 64-bit join of
//! zero extensions, whose step adds to its low half.
//!
//! The move is a valid SSA reordering. The step's operands are the join,
//! which the loop header defines and so dominates the latch, and a value
//! that dominated the step's old position, which dominates the latch
//! because the step flows into the join from the latch. Every reader of
//! the step other than that join input is in the latch at or after the new
//! position.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::hir::{Class, Const128, Function, Op, Value, ValueId};
use super::limits::MAX_VALUES;
use crate::ir::BinaryOp;

/// Steps moved per function at most.
const MAX_STEPS: usize = 256;

/// Where a value is read: by a value of a block's body (block, position),
/// by a block's terminator, or by a join as its input from a block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reader {
    Body(u32, usize),
    Term(u32),
    Phi(ValueId, u32),
}

/// Values followed from a join through the values computed from it.
const MAX_FOLLOWED: usize = 64;

/// Whether `phi`, or a value computed from it (through at most
/// [`MAX_FOLLOWED`] values, any not followed counting as read late), is
/// read at or after position `target` of `latch` or by its terminator.
fn read_late(
    function: &Function,
    readers: &HashMap<ValueId, Vec<Reader>>,
    phi: ValueId,
    latch: u32,
    target: usize,
) -> bool {
    let mut work = vec![phi];
    let mut seen = HashSet::new();
    while let Some(id) = work.pop() {
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > MAX_FOLLOWED {
            return true;
        }
        for reader in readers.get(&id).map(Vec::as_slice).unwrap_or(&[]) {
            match *reader {
                Reader::Term(at) if at == latch => return true,
                Reader::Body(at, index) if at == latch && index >= target => return true,
                Reader::Body(at, index) => {
                    let user = function.blocks[at as usize].body[index];
                    // The step itself reads the join.
                    if !user_is_step(function, user, phi) {
                        work.push(user);
                    }
                }
                _ => {}
            }
        }
    }
    false
}

/// Whether `user` is a step `phi + c` or `phi - c` that flows into `phi`.
fn user_is_step(function: &Function, user: ValueId, phi: ValueId) -> bool {
    let Op::Phi { inputs, .. } = &function.value(phi).op else {
        return false;
    };
    inputs.iter().any(|&(_, input)| input == user)
        && matches!(
            function.value(user).op,
            Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, _) if a == phi
        )
}

/// Whether `op` is the low 32 bits of `whole`.
fn low_half(function: &Function, id: ValueId, whole: ValueId) -> bool {
    let value = function.value(id);
    value.bits == 32 && matches!(value.op, Op::Extract { lo: 0, v } if v == whole)
}

/// Give a 64-bit join a 32-bit one where every value it joins is a 32-bit
/// value zero-extended and a reader takes the low half: `mov ebx, 0; ...;
/// inc ebx` joins RBX, and the step it adds to is a part of it, so
/// [`sink_steps`] and the text saw two values where the source has one
/// counter. The old join becomes the zero extension of the new one, at the
/// start of the block's body, and its low half the new join. Whether any
/// changed.
pub(crate) fn narrow_joins(function: &mut Function) -> bool {
    let zero_extended = |id: ValueId| {
        let value = function.value(id);
        match value.op {
            Op::Const(_) => super::address_constants::number(function, id)
                .is_some_and(|constant| constant <= u128::from(u32::MAX)),
            Op::Ext { signed: false, v } => function.value(v).bits == 32,
            _ => false,
        }
    };
    let inputs_of = |id: ValueId| match &function.value(id).op {
        Op::Phi { inputs, .. } => inputs.iter().map(|&(_, input)| input).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    // Joins of zero-extended values and of one another.
    let mut joins: HashMap<ValueId, u32> = HashMap::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for &phi in &block.phis {
            let value = function.value(phi);
            if value.bits == 64 && value.class == Class::Int {
                joins.insert(phi, index as u32);
            }
        }
    }
    loop {
        let before = joins.len();
        let known: HashSet<ValueId> = joins.keys().copied().collect();
        joins.retain(|&phi, _| {
            inputs_of(phi)
                .iter()
                .all(|input| known.contains(input) || zero_extended(*input))
        });
        if joins.len() == before {
            break;
        }
    }
    if joins.is_empty() {
        return false;
    }
    // Every 64-bit join each value enters.
    let mut entered: HashMap<ValueId, Vec<ValueId>> = HashMap::new();
    for block in &function.blocks {
        for &phi in &block.phis {
            for input in inputs_of(phi) {
                entered.entry(input).or_default().push(phi);
            }
        }
    }
    // The joins whose low half is read, each with all it shares a value
    // with: a join left 64 bits wide would keep a copy of its own. None of
    // them where one cannot be narrow.
    let mut seen: HashSet<ValueId> = HashSet::new();
    let mut wanted: Vec<ValueId> = Vec::new();
    for block in &function.blocks {
        for &id in &block.body {
            let Op::Extract { v, .. } = function.value(id).op else {
                continue;
            };
            if !joins.contains_key(&v) || !low_half(function, id, v) || !seen.insert(v) {
                continue;
            }
            let mut group = vec![v];
            let mut narrow = true;
            let mut at = 0;
            while at < group.len() {
                let phi = group[at];
                at += 1;
                let inputs = inputs_of(phi);
                let shared = inputs
                    .iter()
                    .filter(|&&input| !matches!(function.value(input).op, Op::Const(_)));
                let mut next: Vec<ValueId> = shared.clone().copied().collect();
                next.retain(|input| joins.contains_key(input));
                for value in shared.chain([&phi]) {
                    next.extend(entered.get(value).into_iter().flatten());
                }
                for other in next {
                    if !joins.contains_key(&other) {
                        narrow = false;
                    } else if seen.insert(other) {
                        group.push(other);
                    }
                }
            }
            if narrow {
                wanted.extend(group);
            }
        }
    }
    wanted.sort_unstable();
    if wanted.is_empty() || function.values.len() + 2 * wanted.len() >= MAX_VALUES {
        return false;
    }
    let extended: HashSet<ValueId> = wanted
        .iter()
        .flat_map(|&phi| inputs_of(phi))
        .filter(|&input| matches!(function.value(input).op, Op::Ext { .. }))
        .chain(wanted.iter().copied())
        .collect();
    let push = |function: &mut Function, op: Op, like: ValueId, bits: u16| {
        let like = function.value(like);
        let value = Value {
            op,
            bits,
            uses: 0,
            rule: None,
            ..like.clone()
        };
        function.values.push(value);
        (function.values.len() - 1) as ValueId
    };
    // The narrow joins first: they read one another.
    let narrow: HashMap<ValueId, ValueId> = wanted
        .iter()
        .map(|&phi| {
            let op = function.value(phi).op.clone();
            (phi, push(function, op, phi, 32))
        })
        .collect();
    for &phi in &wanted {
        let new = narrow[&phi];
        let Op::Phi { var, inputs } = function.value(phi).op.clone() else {
            continue;
        };
        let inputs = inputs
            .iter()
            .map(|&(pred, input)| {
                let input = match (narrow.get(&input), function.value(input).op.clone()) {
                    (Some(&join), _) => join,
                    (None, Op::Ext { v, .. }) => v,
                    (None, Op::Const(constant)) => push(
                        function,
                        Op::Const(Const128::new(constant.get())),
                        input,
                        32,
                    ),
                    (None, _) => input,
                };
                (pred, input)
            })
            .collect();
        function.values[new as usize].op = Op::Phi { var, inputs };
        let old = &mut function.values[phi as usize];
        old.op = Op::Ext {
            signed: false,
            v: new,
        };
        let block = &mut function.blocks[joins[&phi] as usize];
        for slot in &mut block.phis {
            if *slot == phi {
                *slot = new;
            }
        }
        block.body.insert(0, phi);
    }
    // Readers of the low half read the join.
    let mut halves: HashMap<ValueId, ValueId> = HashMap::new();
    for block in &function.blocks {
        for &id in &block.body {
            if let Op::Extract { v, .. } = function.value(id).op
                && let Some(&join) = narrow.get(&v)
                && low_half(function, id, v)
            {
                halves.insert(id, join);
            }
        }
    }
    for value in &mut function.values {
        value
            .op
            .map_operands(|operand| halves.get(&operand).copied().unwrap_or(operand));
    }
    for block in &mut function.blocks {
        block.body.retain(|id| !halves.contains_key(id));
        block
            .term
            .map_operands(|operand| halves.get(&operand).copied().unwrap_or(operand));
    }
    // An extension of a join or of what it joins may be read elsewhere: where
    // no reader is in its block, it is computed where it is read, or the
    // loop would keep a copy of the counter for a reader after it.
    let mut at_phi: HashSet<ValueId> = HashSet::new();
    let mut home: HashMap<ValueId, usize> = HashMap::new();
    let mut readers: HashMap<ValueId, BTreeSet<usize>> = HashMap::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for &phi in &block.phis {
            function.value(phi).op.for_each_operand(|operand| {
                at_phi.insert(operand);
            });
        }
        let mut read = |operand: ValueId| {
            if extended.contains(&operand) {
                readers.entry(operand).or_default().insert(index);
            }
        };
        for &id in &block.body {
            if extended.contains(&id) {
                home.insert(id, index);
            }
            function.value(id).op.for_each_operand(&mut read);
        }
        block.term.for_each_operand(&mut read);
    }
    let mut extended: Vec<ValueId> = extended.into_iter().collect();
    extended.sort_unstable();
    for id in extended {
        let (Some(from), Some(blocks)) = (home.get(&id), readers.get(&id)) else {
            continue;
        };
        if at_phi.contains(&id)
            || blocks.contains(from)
            || function.values.len() + blocks.len() >= MAX_VALUES
        {
            continue;
        }
        function.blocks[*from].body.retain(|&other| other != id);
        for (nth, &index) in blocks.iter().enumerate() {
            let mut here = id;
            if nth > 0 {
                let op = function.value(id).op.clone();
                here = push(function, op, id, 64);
                let map = |operand| if operand == id { here } else { operand };
                for at in 0..function.blocks[index].body.len() {
                    let reader = function.blocks[index].body[at];
                    function.values[reader as usize].op.map_operands(map);
                }
                function.blocks[index].term.map_operands(map);
            }
            function.blocks[index].body.insert(0, here);
        }
    }
    function.recount();
    true
}

/// Readers of a load's own width that may read the join's value instead:
/// each is a cast in the text, where a variable of its own is one copy.
const MAX_NARROW_READERS: usize = 3;

/// Give a load that a 64-bit join takes zero-extended and that a few other
/// values read as it is one variable. `mov eax, [p]; test eax, eax; jz` to
/// a return joins RAX, so the text had `v1 = *p; v2 = v1; if (v1 == 0)`:
/// the load's other readers now read the low part of the extension, which
/// is the same bits, and the load has the one reader and is still made
/// once, where it was. Whether any changed.
pub(crate) fn join_loads(function: &mut Function) -> bool {
    // Values a join reads, and every other reader: its block and itself, or
    // `None` for the terminator.
    let mut joined: HashSet<ValueId> = HashSet::new();
    let mut readers: HashMap<ValueId, Vec<Option<ValueId>>> = HashMap::new();
    for block in &function.blocks {
        for &phi in &block.phis {
            function.value(phi).op.for_each_operand(|operand| {
                joined.insert(operand);
            });
        }
        for &id in &block.body {
            function.value(id).op.for_each_operand(|operand| {
                readers.entry(operand).or_default().push(Some(id));
            });
        }
        block
            .term
            .for_each_operand(|operand| readers.entry(operand).or_default().push(None));
    }
    let mut parts: HashMap<ValueId, (ValueId, ValueId)> = HashMap::new();
    for index in 0..function.blocks.len() {
        let mut at = 0;
        while at < function.blocks[index].body.len() {
            let wide = function.blocks[index].body[at];
            at += 1;
            let value = function.value(wide);
            let Op::Ext {
                signed: false,
                v: load,
            } = value.op
            else {
                continue;
            };
            let narrow = function.value(load);
            if value.bits != 64
                || !joined.contains(&wide)
                || joined.contains(&load)
                || !matches!(narrow.op, Op::Load { .. })
                || narrow.class != Class::Int
                || function.split_reads.contains(&load)
                || parts.contains_key(&load)
                || function.values.len() >= MAX_VALUES
            {
                continue;
            }
            let others = readers[&load].iter().filter(|&&by| by != Some(wide));
            if !(1..=MAX_NARROW_READERS).contains(&others.count()) {
                continue;
            }
            let body = &function.blocks[index].body;
            let Some(from) = body[..at - 1].iter().position(|&id| id == load) else {
                continue;
            };
            let part = Value {
                op: Op::Extract { lo: 0, v: wide },
                uses: 0,
                rule: None,
                ..narrow.clone()
            };
            let id = function.values.len() as ValueId;
            function.values.push(part);
            let body = &mut function.blocks[index].body;
            body.remove(at - 1);
            body.splice(from + 1..from + 1, [wide, id]);
            at += 1;
            parts.insert(load, (wide, id));
        }
    }
    if parts.is_empty() {
        return false;
    }
    for (at, value) in function.values.iter_mut().enumerate() {
        value.op.map_operands(|operand| match parts.get(&operand) {
            Some(&(wide, part)) if wide != at as ValueId => part,
            _ => operand,
        });
    }
    for block in &mut function.blocks {
        block
            .term
            .map_operands(|operand| parts.get(&operand).map_or(operand, |&(_, part)| part));
    }
    function.recount();
    true
}

/// Move each loop step whose only readers are the loop's join and values
/// of its latch to the latch, just before its first reader there.
pub(crate) fn sink_steps(function: &mut Function) {
    // Where each value is defined, and who reads it.
    let mut defined: HashMap<ValueId, (u32, usize)> = HashMap::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for (position, &id) in block.body.iter().enumerate() {
            defined.insert(id, (index as u32, position));
        }
    }
    let mut readers: HashMap<ValueId, Vec<Reader>> = HashMap::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for &phi in &block.phis {
            if let Op::Phi { inputs, .. } = &function.value(phi).op {
                for &(pred, input) in inputs.iter() {
                    readers
                        .entry(input)
                        .or_default()
                        .push(Reader::Phi(phi, pred));
                }
            }
        }
        for (position, &id) in block.body.iter().enumerate() {
            function.value(id).op.for_each_operand(|operand| {
                readers
                    .entry(operand)
                    .or_default()
                    .push(Reader::Body(index as u32, position))
            });
        }
        block.term.for_each_operand(|operand| {
            readers
                .entry(operand)
                .or_default()
                .push(Reader::Term(index as u32))
        });
    }
    let mut moves: Vec<(ValueId, u32, usize)> = Vec::new();
    for block in &function.blocks {
        for &phi in &block.phis {
            let Op::Phi { inputs, .. } = &function.value(phi).op else {
                continue;
            };
            for &(latch, next) in inputs.iter() {
                if moves.len() >= MAX_STEPS {
                    break;
                }
                let value = function.value(next);
                let Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, _) = value.op else {
                    continue;
                };
                if a != phi || value.bits != function.value(phi).bits {
                    continue;
                }
                let Some(&(home, position)) = defined.get(&next) else {
                    continue;
                };
                let Some(list) = readers.get(&next) else {
                    continue;
                };
                // The join's input from the latch, once; everything else
                // in the latch.
                let mut first = usize::MAX;
                let mut joins = 0;
                let ok = list.iter().all(|reader| match *reader {
                    Reader::Phi(other, pred) => {
                        joins += 1;
                        other == phi && pred == latch
                    }
                    Reader::Body(at, index) => {
                        if at == latch {
                            first = first.min(index);
                            true
                        } else {
                            false
                        }
                    }
                    Reader::Term(at) => at == latch,
                });
                if !ok || joins != 1 {
                    continue;
                }
                let target = if first == usize::MAX {
                    function.blocks[latch as usize].body.len()
                } else {
                    first
                };
                // Already where it would go.
                if home == latch && (position + 1 == target || position == target) {
                    continue;
                }
                if home == latch && position > target {
                    continue;
                }
                // The join must not be needed where the step would go: no
                // reader of it, or of a value computed from it, at or after
                // that place or in the latch's test, where a value read
                // in place would be printed after the step.
                if read_late(function, &readers, phi, latch, target) {
                    continue;
                }
                moves.push((next, latch, target));
            }
        }
    }
    // Each step goes before the value that stands at its target now
    // (its anchor), or to the end of the latch. A step whose anchor moves
    // itself stays.
    let anchors: Vec<(ValueId, u32, Option<ValueId>)> = moves
        .iter()
        .map(|&(next, latch, target)| {
            (
                next,
                latch,
                function.blocks[latch as usize].body.get(target).copied(),
            )
        })
        .collect();
    let candidates: HashSet<ValueId> = anchors.iter().map(|&(next, ..)| next).collect();
    let anchors: Vec<_> = anchors
        .into_iter()
        .filter(|&(_, _, anchor)| anchor.is_none_or(|anchor| !candidates.contains(&anchor)))
        .collect();
    if anchors.is_empty() {
        return;
    }
    let moving: HashSet<ValueId> = anchors.iter().map(|&(next, ..)| next).collect();
    for block in &mut function.blocks {
        block.body.retain(|id| !moving.contains(id));
    }
    for (next, latch, anchor) in anchors {
        let body = &mut function.blocks[latch as usize].body;
        let at = anchor
            .and_then(|anchor| body.iter().position(|&id| id == anchor))
            .unwrap_or(body.len());
        body.insert(at, next);
    }
}
