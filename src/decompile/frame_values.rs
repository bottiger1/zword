//! Which values of a function may hold an address of its frame, and which
//! stores put one where other code finds it. Two layers ask this before they
//! take a frame slot for the function's own: the one that follows a value
//! parked in a slot (`parked_values.rs`) and the one that gives slots names
//! (`inferred_types.rs`).

use std::collections::{HashMap, HashSet};

use super::calls::entry_stack_offset;
use super::hir::{Function, Op, ValueId, VarId};
use crate::ir::BinaryOp;

/// The values that may hold a frame address or a part of one.
#[derive(Default)]
pub(super) struct FrameValues {
    related: Vec<bool>,
    /// The frame bytes, by entry offset, such a value was stored in.
    kept: HashSet<i64>,
    /// One was stored at a frame address that is no constant.
    anywhere: bool,
}

impl FrameValues {
    /// Every value computed from the stack pointer `sp` or a value of
    /// `known`: a sum, a join, a choice, one half of a vector, anything but
    /// a comparison. A load of a frame slot such a value was stored in is
    /// one too. `known` holds the loaded values that are frame addresses,
    /// with the (offset stored, step) each may be.
    ///
    /// Loads of any other memory and the results of calls are not among
    /// them: they can be one only after a store or a call that gave a frame
    /// address away.
    pub(super) fn new(
        function: &Function,
        sp: VarId,
        known: &HashMap<ValueId, Vec<(i64, i64)>>,
    ) -> Self {
        let count = function.values.len();
        let mut found = Self {
            related: vec![false; count],
            kept: HashSet::new(),
            anywhere: false,
        };
        let mut users: Vec<Vec<ValueId>> = vec![Vec::new(); count];
        let mut work: Vec<ValueId> = known.keys().copied().collect();
        for (id, value) in function.values.iter().enumerate() {
            let id = id as ValueId;
            match value.op {
                Op::LiveIn(var) if var == sp => work.push(id),
                Op::SlotAddr(_) => work.push(id),
                _ => {}
            }
            carried(&value.op, |operand| users[operand as usize].push(id));
        }
        loop {
            while let Some(id) = work.pop() {
                if !std::mem::replace(&mut found.related[id as usize], true) {
                    work.extend(&users[id as usize]);
                }
            }
            for value in &function.values {
                if let Op::Store { addr, v, .. } = value.op
                    && found.related[v as usize]
                {
                    let bytes = i64::from(function.value(v).bits.div_ceil(8));
                    match places(function, sp, known, addr) {
                        Some(at) => found
                            .kept
                            .extend(at.into_iter().flat_map(|at| at..at.saturating_add(bytes))),
                        None => found.anywhere |= found.related[addr as usize],
                    }
                }
            }
            if found.anywhere || !found.kept.is_empty() {
                for (id, value) in function.values.iter().enumerate() {
                    if let Op::Load { addr, .. } = value.op
                        && !found.related[id]
                        && found.related[addr as usize]
                    {
                        let bytes = i64::from(value.bits.div_ceil(8));
                        if places(function, sp, known, addr)
                            .is_none_or(|at| at.iter().any(|&at| found.keeps(at, bytes)))
                        {
                            work.push(id as ValueId);
                        }
                    }
                }
            }
            if work.is_empty() {
                return found;
            }
        }
    }

    /// Whether `id` may hold a frame address or a part of one.
    pub(super) fn contains(&self, id: ValueId) -> bool {
        self.related.get(id as usize).is_none_or(|&related| related)
    }

    /// Whether one of the `bytes` frame bytes from `at` may hold a part of
    /// a frame address the function stored.
    pub(super) fn keeps(&self, at: i64, bytes: i64) -> bool {
        self.anywhere
            || if bytes < self.kept.len() as i64 {
                (at..at.saturating_add(bytes)).any(|at| self.kept.contains(&at))
            } else {
                self.kept
                    .iter()
                    .any(|&kept| at <= kept && kept - at < bytes)
            }
    }

    /// Whether the store `id` may put a frame address anywhere but the
    /// frame: in a global, in an object of the caller or on the heap.
    pub(super) fn gives(&self, function: &Function, sp: VarId, id: ValueId) -> bool {
        match function.value(id).op {
            Op::Store { addr, v, .. } => self.contains(v) && !self.in_frame(function, sp, addr),
            _ => false,
        }
    }

    /// Whether `address` is in the frame whichever way it was computed: a
    /// constant frame address, one a value that is no frame address is added
    /// to, or a join of such ones only.
    fn in_frame(&self, function: &Function, sp: VarId, address: ValueId) -> bool {
        const MAX_VALUES: usize = 64;
        let mut seen: Vec<ValueId> = Vec::new();
        let mut work = vec![address];
        while let Some(id) = work.pop() {
            if seen.contains(&id) || entry_stack_offset(function, id, sp).is_some() {
                continue;
            }
            if seen.len() >= MAX_VALUES {
                return false;
            }
            seen.push(id);
            match &function.value(id).op {
                Op::SlotAddr(_) => {}
                Op::Bin(BinaryOp::Add, a, b) if !self.contains(*b) => work.push(*a),
                Op::Bin(BinaryOp::Add, a, b) if !self.contains(*a) => work.push(*b),
                Op::Bin(BinaryOp::Subtract, a, b) if !self.contains(*b) => work.push(*a),
                // Realigned.
                Op::Bin(BinaryOp::And, a, b) if matches!(function.value(*b).op, Op::Const(_)) => {
                    work.push(*a);
                }
                Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
                Op::Select { t, f, .. } => work.extend([*t, *f]),
                _ => return false,
            }
        }
        true
    }
}

/// The constant entry offsets the frame address `addr` may be; None where
/// it is another address.
fn places(
    function: &Function,
    sp: VarId,
    known: &HashMap<ValueId, Vec<(i64, i64)>>,
    addr: ValueId,
) -> Option<Vec<i64>> {
    if let Some(at) = entry_stack_offset(function, addr, sp) {
        return Some(vec![at]);
    }
    let at = known.get(&addr)?;
    Some(
        at.iter()
            .map(|&(base, step)| base.saturating_add(step))
            .collect(),
    )
}

/// The operands of `op` whose bits its result may be made of. What memory
/// holds is followed from the stores; a call given one gives it away.
fn carried(op: &Op, mut visit: impl FnMut(ValueId)) {
    match op {
        Op::Load { .. }
        | Op::Store { .. }
        | Op::Call(_)
        | Op::Cmp { .. }
        | Op::FloatCmp { .. }
        | Op::Flags { .. }
        | Op::FlagBit { .. }
        | Op::Cond { .. } => {}
        Op::Select { t, f, .. } => {
            visit(*t);
            visit(*f);
        }
        op => op.for_each_operand(visit),
    }
}
