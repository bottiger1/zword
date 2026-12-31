//! Which values of a function may hold an address of its frame, and which
//! stores put one where other code finds it. Two layers ask this before they
//! take a frame slot for the function's own: the one that follows a value
//! parked in a slot (`parked_values.rs`) and the one that gives slots names
//! (`inferred_types.rs`).

use std::collections::{HashMap, HashSet};

use super::calls::entry_stack_offset;
use super::condense_alias::split_value;
use super::hir::{Function, IntrinsicDef, Op, ValueId, ValueOp, VarId};
use crate::ir::{BinaryOp, PackedBinaryOp};

/// Further below an address than any frame reaches.
const ANY_BELOW: i64 = i64::MIN / 2;

/// The values that may hold a frame address or a part of one.
#[derive(Default)]
pub(super) struct FrameValues {
    related: Vec<bool>,
    /// The frame bytes, by entry offset, such a value was stored in.
    kept: HashSet<i64>,
    /// One was stored at a frame address that is no constant.
    anywhere: bool,
}

/// A store of a frame address in the frame.
struct Kept {
    /// Where, by entry offset; None where that is no constant.
    at: Option<i64>,
    bytes: i64,
    value: ValueId,
}

impl Kept {
    /// Whether it leaves the `bytes` at `at` alone.
    fn misses(&self, at: i64, bytes: i64) -> bool {
        self.at
            .is_some_and(|to| to >= at + bytes || to + self.bytes <= at)
    }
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

    /// How far below a frame address the function kept a pointer may be that
    /// it moved down before an access (`*--p`): at most the sum of the
    /// constant steps, or [`ANY_BELOW`] where one is taken again and again or
    /// has no known size. 0 where it moves none down. Unoptimised code stores
    /// each step back into the pointer's slot and loads it for the access,
    /// which then has no offset.
    ///
    /// A move counts when the address of some access comes from it and it
    /// starts from a value that may be a frame address but is not `certain`.
    pub(super) fn moved_down(&self, function: &Function, sp: VarId) -> i64 {
        let mut moves: Vec<(ValueId, i128)> = (0..function.values.len() as ValueId)
            .filter(|&id| self.contains(id))
            .filter_map(|id| Some((id, self.step(function, id)?)))
            .filter(|&(_, step)| step < 0)
            .filter(|&(id, _)| entry_stack_offset(function, id, sp).is_none())
            .collect();
        if moves.is_empty() {
            return 0;
        }
        let mut stores: Vec<Kept> = Vec::new();
        // What an access takes as its address is its own offset, which
        // `lowest_kept_access` reads; every other use is a move.
        let mut moved: HashSet<ValueId> = HashSet::new();
        for (id, value) in function.values.iter().enumerate() {
            match &value.op {
                Op::Store { addr, v, .. } if self.contains(*v) => {
                    moved.insert(*v);
                    if self.contains(*addr) {
                        stores.push(Kept {
                            at: entry_stack_offset(function, *addr, sp),
                            bytes: i64::from(function.value(*v).bits.div_ceil(8)),
                            value: *v,
                        });
                    }
                }
                op => {
                    let base = split_value(function, id as ValueId).map(|(base, _)| base);
                    if base.is_none_or(|base| base == id as ValueId) {
                        carried(op, |operand| {
                            moved.insert(operand);
                        });
                    }
                }
            }
        }
        moves.retain(|&(id, step)| step == i128::from(ANY_BELOW) || moved.contains(&id));
        let certain = self.certain(function, sp, &stores);
        let sources = self.access_sources(function, sp, &stores);
        let mut below: i128 = 0;
        for (id, step) in moves {
            if certain[id as usize] || !sources.contains_key(&id) {
                continue;
            }
            if step == i128::from(ANY_BELOW) || again(&sources, id) {
                return ANY_BELOW;
            }
            below += step;
        }
        i64::try_from(below).map_or(ANY_BELOW, |below| below.max(ANY_BELOW))
    }

    /// The constant `id` adds to a value that may be a frame address, or
    /// [`ANY_BELOW`] where it may take away an amount that is no constant.
    fn step(&self, function: &Function, id: ValueId) -> Option<i128> {
        let value = function.value(id);
        let any = Some(i128::from(ANY_BELOW));
        if let Op::Intrinsic { name, .. } = value.op {
            return match function.intrinsics.get(name as usize) {
                Some(IntrinsicDef::Value {
                    op:
                        ValueOp::PackedBinary {
                            op: PackedBinaryOp::Add | PackedBinaryOp::Subtract,
                            ..
                        },
                    ..
                }) => any,
                _ => None,
            };
        }
        if value.bits != 64 {
            return None;
        }
        match split_value(function, id) {
            Some((base, step)) if base != id => return Some(step),
            _ => {}
        }
        let may_be_negative = |id: ValueId| !super::inferred_types::never_negative(function, id);
        match value.op {
            Op::Bin(BinaryOp::Add, a, b)
                if self.contains(a) && may_be_negative(b)
                    || self.contains(b) && may_be_negative(a) =>
            {
                any
            }
            Op::Bin(BinaryOp::Subtract | BinaryOp::And, a, _) if self.contains(a) => any,
            Op::Bin(BinaryOp::And, _, b) if self.contains(b) => any,
            _ => None,
        }
    }

    /// The values that are constant frame addresses whichever way the function
    /// ran, also through a slot: `reloaded` in `inferred_types.rs` follows
    /// these with their offsets.
    fn certain(&self, function: &Function, sp: VarId, stores: &[Kept]) -> Vec<bool> {
        let place = |addr: ValueId| entry_stack_offset(function, addr, sp);
        let placed = stores.iter().all(|store| store.at.is_some());
        let mut certain: Vec<bool> = (0..function.values.len())
            .map(|id| self.related[id])
            .collect();
        loop {
            let mut changed = false;
            for (id, value) in function.values.iter().enumerate() {
                if !certain[id] {
                    continue;
                }
                let of = |id: ValueId| certain[id as usize];
                let holds = place(id as ValueId).is_some()
                    || match &value.op {
                        Op::Bin(BinaryOp::Add | BinaryOp::Subtract, ..) => {
                            split_value(function, id as ValueId)
                                .is_some_and(|(base, _)| base != id as ValueId && of(base))
                        }
                        Op::Phi { inputs, .. } => inputs.iter().all(|&(_, input)| of(input)),
                        Op::Load { addr, .. } if value.bits == 64 && placed => place(*addr)
                            .is_some_and(|at| {
                                stores.iter().all(|store| {
                                    store.misses(at, 8) || (store.at == Some(at) && of(store.value))
                                })
                            }),
                        _ => false,
                    };
                if !holds {
                    certain[id] = false;
                    changed = true;
                }
            }
            if !changed {
                return certain;
            }
        }
    }

    /// The values the address of a load or store is made of, each with those
    /// it comes from, also through the frame slots they were kept in.
    fn access_sources(
        &self,
        function: &Function,
        sp: VarId,
        stores: &[Kept],
    ) -> HashMap<ValueId, Vec<ValueId>> {
        let mut work: Vec<ValueId> = function
            .values
            .iter()
            .filter_map(|value| match value.op {
                Op::Load { addr, .. } | Op::Store { addr, .. } => Some(addr),
                _ => None,
            })
            .collect();
        let mut found: HashMap<ValueId, Vec<ValueId>> = HashMap::new();
        while let Some(id) = work.pop() {
            if !self.contains(id) || found.contains_key(&id) {
                continue;
            }
            let value = function.value(id);
            let mut from: Vec<ValueId> = Vec::new();
            if let Op::Load { addr, .. } = value.op {
                let bytes = i64::from(value.bits.div_ceil(8));
                let at = entry_stack_offset(function, addr, sp);
                from.extend(
                    stores
                        .iter()
                        .filter(|store| at.is_none_or(|at| !store.misses(at, bytes)))
                        .map(|store| store.value),
                );
            } else {
                carried(&value.op, |operand| from.push(operand));
            }
            work.extend(&from);
            found.insert(id, from);
        }
        found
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

/// Whether `id` may come from an earlier value of itself.
fn again(sources: &HashMap<ValueId, Vec<ValueId>>, id: ValueId) -> bool {
    let mut seen: HashSet<ValueId> = HashSet::new();
    let mut work = vec![id];
    while let Some(next) = work.pop() {
        for &from in sources.get(&next).into_iter().flatten() {
            if from == id {
                return true;
            }
            if seen.insert(from) {
                work.push(from);
            }
        }
    }
    false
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
