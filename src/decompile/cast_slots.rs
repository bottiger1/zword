//! The typing half of the cast-types layer for named frame slots and
//! globals (`PassSet::CAST_TYPES`): a 64-bit slot that only ever holds one
//! inferred pointer type is declared with it, so its stores and loads need
//! no conversion (`g_6b918 = v1;` for `g_6b918 = (uint64_t)v1;`).
//!
//! A global the function only loads, and through the value of which it reads
//! or writes numbers, is declared a pointer too, though no variable holds it:
//! `g_6b918[3]` for `*(float*)(g_6b918 + 0xc)` ([`Pass::pointee_globals`]).

use super::*;

/// What the accesses of one slot say about its type.
#[derive(Default)]
struct SlotUse {
    /// The pointer declaration every value it holds has.
    decl: Option<Decl>,
    /// The groups of the typed pointers it holds, declared alike if it is.
    groups: Vec<u16>,
    /// Its loads.
    loads: Vec<ValueId>,
    /// An access the declaration could not print without a cast.
    refused: bool,
}

impl SlotUse {
    fn join(&mut self, mut decl: Decl) {
        if let Decl::Pointer(_, group) = &mut decl {
            self.groups.push(std::mem::take(group));
        }
        match self.decl {
            None => self.decl = Some(decl),
            Some(known) if known == decl => {}
            Some(_) => self.refused = true,
        }
    }
}

impl Pass<'_> {
    /// The cast-types layer: a named 64-bit frame slot or global, never
    /// passed by address, every store to which writes a variable of one
    /// pointer declaration (a typed pointer or a pointer to a recovered
    /// structure) or 0, and every load of which is given to a variable of
    /// that declaration or compared with 0, is declared that pointer. A
    /// typed pointer's loads must be loads of its value as the pointer
    /// rule records them.
    pub(super) fn pointer_slots(&self, inferred: &mut Inferred) {
        let function = self.function;
        let decl_of = |var: VarIx| match inferred.vars.get(var as usize).copied().flatten() {
            Some(decl @ (Decl::Pointer(..) | Decl::Struct(_))) => Some(decl),
            _ => None,
        };
        let null = |id: ValueId| self.constant(id) == Some(0);
        let mut slots: HashMap<usize, SlotUse> = HashMap::new();
        for (index, value) in function.values.iter().enumerate() {
            let id = index as ValueId;
            let (address, stored) = match value.op {
                Op::Load { addr, .. } => (addr, None),
                Op::Store { addr, v, .. } => (addr, Some(v)),
                _ => continue,
            };
            let bits = match stored {
                Some(v) => function.value(v).bits,
                None => value.bits,
            };
            let Some((slot, _)) = inferred.named_access(address, bits) else {
                // Another width at a named address.
                if let Some(&slot) = inferred.named_at.get(&address) {
                    slots.entry(slot).or_default().refused = true;
                }
                continue;
            };
            let entry = slots.entry(slot).or_default();
            match stored {
                Some(v) => {
                    // A variable or a parameter of the declaration.
                    let decl = match (self.tree.var(v), &function.value(v).op) {
                        (Some(var), _) => decl_of(var),
                        (None, &Op::LiveIn(register)) => match inferred.params.get(&register) {
                            Some(&decl @ (Decl::Pointer(..) | Decl::Struct(_))) => Some(decl),
                            _ => None,
                        },
                        _ => None,
                    };
                    match decl {
                        Some(decl) => entry.join(decl),
                        None if self.tree.var(v).is_none() && null(v) => {}
                        None => entry.refused = true,
                    }
                }
                None => {
                    entry.loads.push(id);
                    if let Some(var) = self.tree.var(id) {
                        match decl_of(var) {
                            Some(decl) => entry.join(decl),
                            None => entry.refused = true,
                        }
                        continue;
                    }
                    let users = self.printed.get(&id).map_or(&[][..], Vec::as_slice);
                    if users.is_empty() {
                        entry.refused = true;
                    }
                    for &user in users {
                        let User::Value(reader) = user else {
                            entry.refused = true;
                            continue;
                        };
                        match function.value(reader).op {
                            Op::Phi { .. } => match self.tree.var(reader).and_then(decl_of) {
                                Some(decl) => entry.join(decl),
                                None => entry.refused = true,
                            },
                            Op::Cmp {
                                pred: Pred::Eq | Pred::Ne,
                                a,
                                b,
                            } if a != b && null(if a == id { b } else { a }) => {}
                            _ => entry.refused = true,
                        }
                    }
                }
            }
        }
        let mut slots: Vec<(usize, SlotUse)> = slots.into_iter().collect();
        slots.sort_unstable_by_key(|(slot, _)| *slot);
        for (slot, found) in slots {
            let Some(decl) = found.decl.filter(|_| !found.refused) else {
                continue;
            };
            let Some(named) = inferred.named.get(slot) else {
                continue;
            };
            if named.bits != 64
                || named.split
                || named.taken
                || inferred.named_types.contains_key(&slot)
                || inferred.split_at.values().any(|&other| other == slot)
            {
                continue;
            }
            if let Decl::Pointer(width, _) = decl
                && !found
                    .loads
                    .iter()
                    .all(|load| matches!(inferred.pointer_loads.get(load), Some(&(own, _)) if own == width))
            {
                continue;
            }
            let decl = match decl {
                Decl::Pointer(width, _) => {
                    inferred.join_groups(&found.groups);
                    let group = found.groups[0];
                    inferred.named_groups.insert(slot, (width, group));
                    Decl::Pointer(width, group)
                }
                decl => decl,
            };
            let spelling = inferred.spelling(decl);
            inferred.named_types.insert(slot, spelling);
            inferred.named_decls.insert(slot, decl);
            if let Decl::Pointer(..) = decl {
                inferred.named_pointers.extend(found.loads);
            }
        }
    }

    /// The declaration of a global the text reads in place as the address of
    /// numbers.
    ///
    /// Every access of the global is a load of all its 64 bits. One a
    /// variable takes is a pointer of the width already or
    /// is converted, `(uint64_t)g_6b918`. The width is that of a lane an SSE
    /// operation takes or gives, and the one that saves the most casts: an
    /// access of it at a whole number of elements saves one, one of another
    /// width there keeps its own, and one elsewhere, like any read of the
    /// pointer as an integer, costs one. Whether the elements print as
    /// numbers the reads of the text decide, as for a variable
    /// (`Printer::lane_types`).
    pub(super) fn pointee_globals(&self, inferred: &mut Inferred) {
        let function = self.function;
        let mut slots: std::collections::BTreeMap<usize, Vec<ValueId>> = Default::default();
        let mut refused: std::collections::BTreeSet<usize> = Default::default();
        for (index, value) in function.values.iter().enumerate() {
            let id = index as ValueId;
            let (address, load) = match value.op {
                Op::Load { addr, .. } => (addr, value.bits == 64),
                Op::Store { addr, .. } => (addr, false),
                _ => continue,
            };
            let Some(&slot) = inferred.named_at.get(&address) else {
                continue;
            };
            if load {
                slots.entry(slot).or_default().push(id);
            } else {
                refused.insert(slot);
            }
        }
        for (slot, loads) in slots {
            let Some(named) = inferred.named.get(slot) else {
                continue;
            };
            if refused.contains(&slot)
                || !matches!(named.place, Place::Global(_))
                || named.bits != 64
                || named.split
                || named.taken
                || named.structure.is_some()
                || inferred.named_types.contains_key(&slot)
                || inferred.named_decls.contains_key(&slot)
                || inferred.split_at.values().any(|&other| other == slot)
            {
                continue;
            }
            let Some(uses) = self.pointee_uses(inferred, &loads) else {
                continue;
            };
            let best = [32u16, 64]
                .into_iter()
                .filter(|&width| uses.lanes.contains(&width))
                .filter(|&width| uses.held.iter().all(|&(own, _)| own == width))
                .map(|width| (uses.saved(width), width))
                .filter(|&(saved, _)| saved > 0)
                .max_by_key(|&(saved, width)| (saved, std::cmp::Reverse(width)));
            let Some((_, width)) = best else {
                continue;
            };
            // A group of its own, with those of the variables that hold it.
            let Ok(group) = u16::try_from(inferred.group_parent.len()) else {
                continue;
            };
            if group >= u16::MAX - 1 {
                continue;
            }
            inferred.group_parent.push(group);
            let mut groups: Vec<u16> = uses.held.iter().map(|&(_, group)| group).collect();
            groups.push(group);
            inferred.join_groups(&groups);
            for &(step, base, far) in &uses.steps {
                let elements = match far {
                    Stepped::Bytes(bytes) if bytes % i64::from(width / 8) == 0 => {
                        Step::Elements(bytes / i64::from(width / 8))
                    }
                    Stepped::Integer(value) => match self.scaled_index(value) {
                        Some((index, bytes)) if bytes == u64::from(width / 8) => Step::Index(index),
                        _ => continue,
                    },
                    _ => continue,
                };
                inferred.steps.insert(step, (base, elements));
            }
            if uses.several(width) {
                inferred.stepped.insert(inferred.pointer_group(group));
                inferred.stepped.insert(group);
            }
            let decl = Decl::Pointer(width, group);
            inferred.named_types.insert(slot, decl.spelling());
            inferred.named_decls.insert(slot, decl);
            inferred.named_groups.insert(slot, (width, group));
            inferred.named_pointers.extend(
                loads
                    .iter()
                    .filter(|load| inferred.pointer_loads.contains_key(load)),
            );
        }
    }

    /// How the values `loads` of one global are read, `None` where one is
    /// read in a way a pointer cannot be.
    fn pointee_uses(&self, inferred: &Inferred, loads: &[ValueId]) -> Option<PointeeUses> {
        let function = self.function;
        let mut uses = PointeeUses::default();
        for &load in loads {
            if let Some(var) = self.tree.var(load) {
                match inferred.vars.get(var as usize).copied().flatten() {
                    Some(Decl::Pointer(width, group)) => {
                        uses.held.push((width, group));
                        // What the variable points to is printed as it is.
                        uses.lanes.push(width);
                    }
                    // Converted either way.
                    Some(Decl::Struct(_)) => {}
                    _ => uses.casts += 1,
                }
                continue;
            }
            for &user in self.printed.get(&load).map_or(&[][..], Vec::as_slice) {
                let reader = match user {
                    User::Argument => continue,
                    User::Whole(_) => {
                        uses.casts += 1;
                        continue;
                    }
                    User::Value(reader) => reader,
                };
                if let Some(width) = self.access_width(reader, load) {
                    uses.accesses.push((width, Stepped::Bytes(0)));
                    if self.moves_lane(reader) {
                        uses.lanes.push(width);
                    }
                    continue;
                }
                match function.value(reader).op {
                    Op::Cmp {
                        pred: Pred::Eq | Pred::Ne,
                        a,
                        b,
                    } if a != b && self.constant(if a == load { b } else { a }) == Some(0) => {}
                    // Joined into a variable, or called through.
                    Op::Phi { .. } => return None,
                    Op::Call(_) if !self.passes(reader, load) => return None,
                    Op::Call(_) => {}
                    Op::Bin(..) if self.tree.var(reader).is_none() => {
                        let Some(far) = self.step_of(reader, load, &HashMap::new()) else {
                            uses.casts += 1;
                            continue;
                        };
                        uses.steps.push((reader, load, far));
                        for &next in self.printed.get(&reader).map_or(&[][..], Vec::as_slice) {
                            let User::Value(access) = next else {
                                uses.casts += usize::from(next != User::Argument);
                                continue;
                            };
                            if let Some(width) = self.access_width(access, reader) {
                                uses.accesses.push((width, far));
                                if self.moves_lane(access) {
                                    uses.lanes.push(width);
                                }
                            } else if matches!(function.value(access).op, Op::Phi { .. }) {
                                return None;
                            } else if !self.passes(access, reader) {
                                uses.casts += 1;
                            }
                        }
                        // An address of another width costs what it is
                        // converted for.
                        if far_index(far).is_some_and(|value| self.scaled_index(value).is_none()) {
                            uses.casts += 1;
                        }
                    }
                    _ => uses.casts += 1,
                }
            }
        }
        for (width, far) in &mut uses.accesses {
            // An index in elements of another width is no whole step.
            if let Stepped::Integer(value) = *far {
                let scale = self.scaled_index(value).map(|(_, bytes)| bytes);
                if scale != Some(u64::from(*width / 8)) {
                    *far = Stepped::Bytes(1);
                }
            }
        }
        Some(uses)
    }
}

/// The integer a step adds.
fn far_index(far: Stepped) -> Option<ValueId> {
    match far {
        Stepped::Integer(value) => Some(value),
        _ => None,
    }
}

/// What is read through the values of one global.
#[derive(Debug, Default)]
struct PointeeUses {
    /// The widths and groups of the typed pointers that hold it.
    held: Vec<(u16, u16)>,
    /// The width of each access and how far from the pointer it is.
    accesses: Vec<(u16, Stepped)>,
    /// The steps printed in place, from which value, how far.
    steps: Vec<(ValueId, ValueId, Stepped)>,
    /// The widths of the accesses that move a number.
    lanes: Vec<u16>,
    /// Reads that convert the pointer.
    casts: usize,
}

impl PointeeUses {
    /// The casts a declaration as a pointer to `width` bits saves.
    fn saved(&self, width: u16) -> i64 {
        let one = |&(own, far): &(u16, Stepped)| {
            let whole = match far {
                Stepped::Bytes(bytes) => bytes % i64::from(width / 8) == 0,
                _ => own == width,
            };
            match whole {
                true => i64::from(own == width),
                false => -1,
            }
        };
        let accesses: i64 = self.accesses.iter().map(one).sum();
        // A variable takes the pointer without a conversion.
        accesses + self.held.len() as i64 - self.casts as i64
    }

    /// Whether elements past the first are read as `width` bits.
    fn several(&self, width: u16) -> bool {
        self.accesses
            .iter()
            .any(|&(own, far)| own == width && far != Stepped::Bytes(0))
    }
}
