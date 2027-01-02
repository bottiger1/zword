//! Variables that hold a `float` or a `double` (the readable-text layer).
//!
//! `float::float_vars` declares a variable `float` where an operation
//! gives every value it holds. This module adds the variables whose values
//! come from elsewhere (a load, a constant, a call's XMM0, the low lane of
//! a register) and that the text reads as a lane.
//!
//! The decision is made on what a printing actually did, not on a model of
//! it: the printer notes every read of a variable where it prints it
//! ([`LaneRead`]), and a read nothing described counts as one of the whole
//! value as an integer or vector. A variable is then declared `float`
//! (`double`) where some reader takes it as that lane, or an operation gives
//! it one, and
//!
//! - it is as wide as the lane and most readers take it as that lane. A
//!   value that is only copied or stored shows no type and keeps its
//!   integer one; so does a value read as an integer as often as it is
//!   computed with. The readers of the other kind spell the conversion
//!   out; or
//! - it is an XMM register's 128 bits and every reader takes the low lane
//!   alone, or puts the lanes above it into another such variable. The
//!   variable then holds that lane: no reader of the text can see the lanes
//!   above it.
//!
//! The text is printed again with the declarations, and the reads of that
//! printing are checked against them: a register's variable that some
//! reader turns out to take whole is given up. Every read and write converts
//! by the declared type (`__float_from_bits(x)`, `__float_bits(v)`), so a
//! wrong guess here costs readability and never the value. Assigning,
//! loading and storing a `float` moves its 32 bits, a NaN's payload
//! included, as MOVSS does.

use super::*;
use crate::decompile::hir::RetLoc;
use crate::ssa::Variable;

/// The group of a pointer another function's text declares: its spelling is
/// not this printing's to choose.
pub(super) const NO_GROUP: u16 = u16::MAX;

/// How the text reads a variable about to be printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LaneRead {
    /// As the low lane of these bits.
    Lane(u16),
    /// As its low bits, this many, moved unchanged to memory: no type is
    /// shown, but a variable that holds one lane has those bits only.
    Moved(u16),
    /// As its low bits, moved unchanged into this variable.
    Into(VarIx),
    /// For the bits above the lane written over it into this variable.
    Upper(VarIx),
    /// Named in a comment, which reads nothing.
    Named,
}

/// Memory the text gives a name and a type, whose declaration may be a
/// `float` as a variable's may.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum LanePlace {
    /// The field at this offset of a structure (`Inferred::structs`).
    Field(usize, u64),
    /// A frame slot or a global (`Inferred::named`).
    Named(usize),
    /// The elements of an array at a fixed address
    /// (`Inferred::global_arrays`).
    Array(usize),
    /// The stack argument at this offset (`Inferred::stack_params`).
    Stack(i64),
    /// What the typed pointers of this group point to
    /// (`Inferred::pointer_group`), of this width.
    Pointee(u16, u16),
    /// Bytes of the frame the text has no name for, at this offset from the
    /// entry stack pointer and of this width (`*(float*)(rsp - 0x18)`).
    /// They have no declaration of their own: the lane is how each access
    /// of them is spelled.
    Frame(i64, u16),
    /// Every field of a structure of this index: its pointers are declared
    /// `float *` and its fields print as elements. Never in the log; it
    /// follows from the fields ([`Printer::element_structures`]).
    Elements(usize),
}

/// The bytes up to which a structure of nothing but lanes is an array of
/// them: a vector or a matrix. A larger one keeps its offsets.
const MAX_ELEMENTS: u64 = 64;

/// Whether these bits are zero, a normal number or an infinity.
fn plain_number(constant: u128, bits: u16) -> bool {
    let (exponent, mantissa) = match bits {
        32 => (constant >> 23 & 0xff, constant & 0x7f_ffff),
        _ => (constant >> 52 & 0x7ff, constant & 0xf_ffff_ffff_ffff),
    };
    match exponent {
        0 => mantissa == 0,
        0xff if bits == 32 => mantissa == 0,
        0x7ff => mantissa == 0,
        _ => true,
    }
}

/// The spelling of `decl` with the lanes a printing declares.
pub(super) fn decl_spelling(
    decls: &crate::decompile::inferred_types::Inferred,
    lanes: Option<&LaneVars>,
    decl: crate::decompile::inferred_types::Decl,
) -> String {
    use crate::decompile::inferred_types::Decl;
    let place = match decl {
        Decl::Pointer(bits, group) => LanePlace::Pointee(decls.pointer_group(group), bits),
        Decl::Struct(index) => LanePlace::Elements(usize::from(index)),
        _ => return decls.spelling(decl),
    };
    match lanes.and_then(|lanes| lanes.places.get(&place)) {
        Some(&bits) => format!("{} *", float::float_type(bits)),
        None => decls.spelling(decl),
    }
}

/// The reads of one variable, or the reads and writes of one place, in one
/// printing.
#[derive(Debug, Clone, Default)]
struct LaneUse {
    lane: Option<u16>,
    /// How many were of that lane.
    lanes: u32,
    /// Read otherwise, or as lanes of two widths.
    other: u32,
    /// A read printed the value just put into the variable in its place, as
    /// the integer it is: the variable is no lane.
    replaced: bool,
    /// How many moved its bits unchanged.
    moves: u32,
    /// How many low bits are moved unchanged to memory.
    moved: Vec<u16>,
    into: Vec<VarIx>,
    upper: Vec<VarIx>,
}

/// The reads of every variable and place in one printing.
#[derive(Debug, Default)]
pub(super) struct LaneLog {
    /// The variables, then the places as they were met.
    vars: Vec<LaneUse>,
    places: Vec<(LanePlace, u16)>,
    /// The loads and stores about to be printed that move bits unchanged,
    /// and where to.
    moves: Vec<(ValueId, LaneRead)>,
    /// The operands about to be printed and how each is read. An entry is
    /// used by the first read of its value and removed by the site that
    /// made it.
    pending: Vec<(ValueId, LaneRead)>,
    /// The assignment being printed.
    assigning: Option<(VarIx, ValueId)>,
}

impl LaneLog {
    pub(super) fn new(vars: usize) -> Self {
        Self {
            vars: vec![LaneUse::default(); vars],
            ..Self::default()
        }
    }

    fn note(&mut self, var: VarIx, read: Option<LaneRead>) {
        let Some(uses) = self.vars.get_mut(var as usize) else {
            return;
        };
        fn add<T: PartialEq>(list: &mut Vec<T>, item: T) {
            if !list.contains(&item) {
                list.push(item);
            }
        }
        if matches!(read, Some(LaneRead::Moved(_) | LaneRead::Into(_))) {
            uses.moves += 1;
        }
        match read {
            Some(LaneRead::Lane(bits)) if uses.lane.is_none_or(|own| own == bits) => {
                uses.lane = Some(bits);
                uses.lanes += 1;
            }
            Some(LaneRead::Moved(bits)) => add(&mut uses.moved, bits),
            Some(LaneRead::Into(to)) => add(&mut uses.into, to),
            Some(LaneRead::Upper(to)) => add(&mut uses.upper, to),
            Some(LaneRead::Named) => {}
            _ => uses.other += 1,
        }
    }
}

/// The lane types of a printing's variables and places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LaneVars {
    pub(super) vars: Vec<Option<u16>>,
    pub(super) places: std::collections::BTreeMap<LanePlace, u16>,
    /// Of the places, the elements some of which are read or written as
    /// integers: the declaration proves nothing about bits that only move.
    mixed: std::collections::BTreeSet<LanePlace>,
    /// Variables given up: a reader takes more of them than the lane.
    refused: Vec<bool>,
}

impl Printer<'_> {
    /// The operand `id`, about to be printed, is read as `read`. The caller
    /// passes what this returns to [`Self::lane_read_done`].
    pub(super) fn lane_read_as(&mut self, id: ValueId, read: LaneRead) -> usize {
        let mark = self.lanes.pending.len();
        if self.tree.var(id).is_some() {
            self.lanes.pending.push((id, read));
        }
        mark
    }

    /// The mark of the operands announced so far.
    pub(super) fn lane_mark(&self) -> usize {
        self.lanes.pending.len()
    }

    /// One value stored to several places is about to be printed once: the
    /// reads announced since `mark` are all of it.
    pub(super) fn lane_stores_joined(&mut self, mark: usize) {
        while self.lanes.pending.len() > mark + 1 {
            if let Some((id, read)) = self.lanes.pending.pop()
                && let Some(var) = self.tree.var(id)
            {
                self.lanes.note(var, Some(read));
            }
        }
    }

    pub(super) fn lane_read_done(&mut self, mark: usize) {
        self.lanes.pending.truncate(mark);
        self.lanes.moves.clear();
        self.lane_read = None;
    }

    /// Note a read of `var` through `id`, as the innermost site that
    /// announced it says.
    pub(super) fn note_lane_read(&mut self, var: VarIx, id: ValueId) {
        let read = self
            .lanes
            .pending
            .iter()
            .rposition(|&(at, _)| at == id)
            .map(|position| self.lanes.pending.remove(position).1);
        self.lanes.note(var, read);
    }

    /// Note a read of `var` that no site describes.
    pub(super) fn note_lane_other(&mut self, var: VarIx) {
        self.lanes.note(var, None);
        if let Some(uses) = self.lanes.vars.get_mut(var as usize) {
            uses.replaced = true;
        }
    }

    /// Note the copy `dst = src` of one variable to another.
    pub(super) fn note_lane_move(&mut self, dst: VarIx, src: VarIx) {
        self.lanes.note(src, Some(LaneRead::Into(dst)));
    }

    /// The assignment of `id` to `var` is about to be printed: its operand
    /// moves into the variable where the value is that operand's low bits.
    pub(super) fn lane_assignment(&mut self, var: VarIx, id: ValueId) -> usize {
        self.lanes.assigning = Some((var, id));
        // What a sign change or a choice moves is what it is given.
        if float::lane_form(self.function, id).is_some() {
            let mark = self.lanes.pending.len();
            self.lane_moves(id, LaneRead::Into(var), 0);
            return mark;
        }
        if let Some(changed) = self.sign_changed(id) {
            let mark = self.lanes.pending.len();
            self.lane_moves(changed, LaneRead::Into(var), 1);
            return mark;
        }
        // A register whose low lane changes its sign (`v1 = v1 ^ mask`): the
        // lanes above it are the operand's with the mask's bits, so a
        // variable read for its low lane alone takes that lane alone.
        if self.bits(id) == 128
            && let Some((_, operand, _)) = crate::decompile::calls::sign_idiom(self.function, id)
        {
            return self.lane_read_as(operand, LaneRead::Into(var));
        }
        let source = match self.function.value(id).op {
            Op::Extract { lo: 0, v } | Op::Ext { signed: false, v } => v,
            Op::Load { .. } => id,
            _ => return self.lanes.pending.len(),
        };
        // Widened to a wider integer, it is read as one.
        let whole = self.tree.vars.get(var as usize).map(|info| info.bits);
        if whole.is_some_and(|bits| bits > self.bits(source) && bits != 128) {
            return self.lanes.pending.len();
        }
        if source != id || self.tree.var(source).is_none() {
            self.lanes.moves.push((source, LaneRead::Into(var)));
        }
        if source == id {
            return self.lanes.pending.len();
        }
        self.lane_read_as(source, LaneRead::Into(var))
    }

    /// The lane whose sign `id` is the change or the absolute value of, in a
    /// register that holds that lane alone.
    fn sign_changed(&self, id: ValueId) -> Option<ValueId> {
        float::taken_lane(self.function, id)?;
        let Op::Extract { v, .. } = self.function.value(id).op else {
            return None;
        };
        let (_, operand, _) = crate::decompile::calls::sign_idiom(self.function, v)?;
        match self.function.value(operand).op {
            Op::Ext { signed: false, v }
                if self.tree.var(operand).is_none()
                    && self.tree.var(v).is_some()
                    && self.bits(v) == self.bits(id) =>
            {
                Some(v)
            }
            _ => None,
        }
    }

    /// The values the sign changes and choices of `id` move are about to be
    /// printed, each read as `read`. Whether they are all known, and the
    /// lane one of them is.
    fn lane_moves(&mut self, id: ValueId, read: LaneRead, depth: u8) -> (bool, Option<u16>) {
        let bits = self.bits(id);
        if self.tree.var(id).is_some() && depth > 0 {
            self.lane_read_as(id, read);
            return (true, self.float_bits(id));
        }
        if let Some(form) = float::lane_form(self.function, id).filter(|_| depth < 8) {
            let mut each = |id: ValueId| self.lane_moves(id, read, depth + 1);
            return match form {
                float::LaneForm::Sign(_, operand) => each(operand),
                float::LaneForm::Choice(_, t, f) => {
                    let (t, f) = (each(t), each(f));
                    (t.0 && f.0, t.1.or(f.1))
                }
            };
        }
        match self.function.value(id).op {
            Op::Const(_) => (true, None),
            Op::Load { addr, .. } => {
                self.lanes.moves.push((id, read));
                let place = self.lane_place(id, bits, addr);
                (true, place.and_then(|place| self.moved_lane(place)))
            }
            Op::Extract { lo: 0, v } if self.bits(v) == 128 && self.tree.var(v).is_some() => {
                self.lane_read_as(v, read);
                (true, self.float_bits(v))
            }
            _ => (false, self.float_bits(id)),
        }
    }

    pub(super) fn lane_assignment_done(&mut self, mark: usize) {
        self.lanes.assigning = None;
        self.lane_read_done(mark);
    }

    /// `__insert32_into128_at0(into, v)` is about to be printed for `id`,
    /// `into` first: what it is assigned to takes the lanes above the
    /// written one from `into` and the lane from `v`.
    pub(super) fn lane_insert(&mut self, id: ValueId, into: ValueId, v: ValueId) -> usize {
        let mark = self.lanes.pending.len();
        if let Some((var, value)) = self.lanes.assigning
            && value == id
            && self.bits(id) == 128
        {
            self.lane_read_as(v, LaneRead::Into(var));
            // Above `v`'s entry: the first read of a value both name is
            // `into`.
            self.lane_read_as(into, LaneRead::Upper(var));
        }
        mark
    }

    /// The named place the load or store `id` of `bits` at `address`
    /// accesses, as [`Self::dereference`] prints it.
    pub(super) fn lane_place(&self, id: ValueId, bits: u16, address: ValueId) -> Option<LanePlace> {
        if !self.floats || !self.inferred() {
            return None;
        }
        if let Some(&(index, offset)) = self.decls.frame_fields.get(&address)
            && let Some(structure) = self
                .decls
                .named
                .get(index)
                .and_then(|named| named.structure)
        {
            return self
                .decls
                .structs
                .get(usize::from(structure))?
                .fields
                .iter()
                .any(|field| {
                    field.offset == offset && field.bits == bits && field.pointee.is_none()
                })
                .then_some(LanePlace::Field(usize::from(structure), offset));
        }
        if let Some(param) = self.decls.stack_params.access(id) {
            return Some(LanePlace::Stack(param.offset));
        }
        if self
            .types
            .is_some_and(|types| types.field(address, bits).is_some())
        {
            return None;
        }
        if let Some((base, index, field)) = self.decls.struct_field(address, bits)
            && self.struct_pointer(base) == Some(index as u16)
        {
            return field
                .pointee
                .is_none()
                .then_some(LanePlace::Field(index, field.offset));
        }
        if let Some(&(array, _)) = self.decls.array_at.get(&address) {
            return Some(LanePlace::Array(array));
        }
        let Some((index, named)) = self.decls.named_access(address, bits) else {
            // An element of a typed pointer. The groups of one address are
            // those of one pointer.
            let Some((width, group)) = self.element_access(address, bits) else {
                return self
                    .frame_offset(address)
                    .filter(|_| matches!(bits, 32 | 64))
                    .map(|offset| LanePlace::Frame(offset, bits));
            };
            return (group != NO_GROUP && matches!(width, 32 | 64))
                .then(|| LanePlace::Pointee(self.decls.pointer_group(group), width));
        };
        (named.array == 0
            && named.structure.is_none()
            && !self.decls.named_types.contains_key(&index)
            && !self.decls.named_decls.contains_key(&index)
            && !self.decls.named_pointers.contains(&id))
        .then_some(LanePlace::Named(index))
    }

    /// The offset from the entry stack pointer of a frame address.
    fn frame_offset(&self, address: ValueId) -> Option<i64> {
        let sp = crate::decompile::calls::stack_pointer(self.summary.convention?)?;
        let sp =
            self.function.vars.iter().position(
                |var| matches!(&var.variable, Variable::Register { root } if root == sp),
            )?;
        crate::decompile::calls::entry_stack_offset(self.function, address, sp as _)
    }

    /// The width the text declares `place` with.
    fn lane_place_bits(&self, place: LanePlace) -> Option<u16> {
        match place {
            LanePlace::Field(index, offset) => self
                .decls
                .structs
                .get(index)?
                .fields
                .iter()
                .find(|field| field.offset == offset)
                .map(|field| field.bits),
            LanePlace::Named(index) => self.decls.named.get(index).map(|named| named.bits),
            LanePlace::Array(index) => self.decls.global_arrays.get(index).map(|&(_, bits)| bits),
            LanePlace::Stack(offset) => self.decls.stack_params.at(offset).map(|param| param.bits),
            LanePlace::Pointee(_, bits) | LanePlace::Frame(_, bits) => Some(bits),
            LanePlace::Elements(_) => None,
        }
    }

    /// The lane this printing declares `place` as.
    pub(super) fn declared_lane(&self, place: LanePlace) -> Option<u16> {
        self.vectors.lanes.as_ref()?.places.get(&place).copied()
    }

    /// The lane bits moved unchanged from or to `place` are, by its
    /// declaration.
    pub(super) fn moved_lane(&self, place: LanePlace) -> Option<u16> {
        let lanes = self.vectors.lanes.as_ref()?;
        self.declared_lane(place)
            .filter(|_| !lanes.mixed.contains(&place))
    }

    /// The type of a pointer to elements of `bits` in `group`:
    /// `uint32_t *`, or `float *` where its accesses are lanes.
    pub(super) fn element_pointer(&self, bits: u16, group: u16) -> String {
        self.decl_spelling(crate::decompile::inferred_types::Decl::Pointer(bits, group))
    }

    /// The spelling of `decl` in this printing.
    pub(super) fn decl_spelling(&self, decl: crate::decompile::inferred_types::Decl) -> String {
        decl_spelling(self.decls, self.vectors.lanes.as_ref(), decl)
    }

    /// The type of the pointer whose value `id` loads, if it is one's.
    pub(super) fn pointer_load_type(&self, id: ValueId) -> Option<String> {
        let &(bits, group) = self.decls.pointer_loads.get(&id)?;
        Some(self.element_pointer(bits, group))
    }

    /// The type of a named slot or global declared an inferred pointer.
    pub(super) fn named_type(&self, index: usize) -> Option<String> {
        if let Some(&(bits, group)) = self.decls.named_groups.get(&index) {
            return Some(self.element_pointer(bits, group));
        }
        let &decl = self.decls.named_decls.get(&index)?;
        Some(self.decl_spelling(decl))
    }

    /// Add the structures every field of which `places` declares one lane:
    /// pointers to them are pointers to that lane. A structure an object of
    /// the frame has keeps its fields.
    fn element_structures(&self, places: &mut std::collections::BTreeMap<LanePlace, u16>) {
        for (index, structure) in self.decls.structs.iter().enumerate() {
            let framed = self
                .decls
                .named
                .iter()
                .any(|named| named.structure.map(usize::from) == Some(index));
            let mut lane = None;
            let all = structure.fields.iter().all(|field| {
                let own = places.get(&LanePlace::Field(index, field.offset)).copied();
                own.is_some() && *lane.get_or_insert(own) == own
            });
            if let Some(lane) = lane.flatten().filter(|_| all && !framed)
                && structure
                    .fields
                    .last()
                    .is_some_and(|field| field.offset + u64::from(field.bits / 8) <= MAX_ELEMENTS)
            {
                places.insert(LanePlace::Elements(index), lane);
            }
        }
    }

    /// The entry of `place` in the log of this printing.
    fn lane_place_node(&mut self, place: LanePlace) -> Option<VarIx> {
        let bits = self.lane_place_bits(place)?;
        let vars = self.tree.vars.len();
        let index = match self
            .lanes
            .places
            .iter()
            .position(|&(known, _)| known == place)
        {
            Some(index) => index,
            None => {
                self.lanes.places.push((place, bits));
                self.lanes.vars.push(LaneUse::default());
                self.lanes.places.len() - 1
            }
        };
        Some((vars + index) as VarIx)
    }

    /// Note the load or store `id` of `place`, printed as the lane `lane`
    /// or as an integer, unless its site announced a move.
    pub(super) fn note_lane_place(&mut self, place: LanePlace, id: ValueId, lane: Option<u16>) {
        let read = match self.lanes.moves.iter().position(|&(at, _)| at == id) {
            Some(index) => Some(self.lanes.moves.remove(index).1),
            None => lane.map(LaneRead::Lane),
        };
        if let Some(node) = self.lane_place_node(place) {
            self.lanes.note(node, read);
        }
    }

    /// The store `id` of `v` at `address` is about to be printed: the lane
    /// it prints as, where the value is one or the bits move from or to a
    /// place declared as one. The caller passes the mark to
    /// [`Self::lane_read_done`].
    pub(super) fn lane_store(
        &mut self,
        id: ValueId,
        address: ValueId,
        v: ValueId,
    ) -> (usize, Option<u16>) {
        let mark = self.lanes.pending.len();
        let bits = self.bits(v);
        if self.float_bits(v) == Some(bits) {
            return (mark, Some(bits));
        }
        if !self.floats || !matches!(bits, 32 | 64) {
            return (mark, None);
        }
        // One lane of what a packed operation gives, or a number loaded for
        // the store.
        if self.tree.var(v).is_none()
            && (float::packed_lane(self.function, v) || self.loaded_number(v).is_some())
        {
            return (mark, Some(bits));
        }
        let to = self.lane_place(id, bits, address);
        let node = to.and_then(|place| self.lane_place_node(place));
        let read = node.map_or(LaneRead::Moved(bits), LaneRead::Into);
        let mut lane = to.and_then(|place| self.moved_lane(place));
        // The register whose low lane is stored.
        let source = match self.function.value(v).op {
            Op::Extract { lo: 0, v: register }
                if self.tree.var(v).is_none() && self.bits(register) == 128 =>
            {
                register
            }
            _ => v,
        };
        let form = self.tree.var(v).is_none() && float::lane_form(self.function, v).is_some();
        let moved = if form {
            let (known, own) = self.lane_moves(v, read, 0);
            lane = lane.or(own);
            known
        } else if self.tree.var(source).is_some() {
            self.lane_read_as(source, read);
            true
        } else {
            match self.function.value(source).op {
                // Of an XMM register the function received.
                Op::LiveIn(_) if source != v => {
                    self.lane_read = Some((source, bits));
                    true
                }
                // Bits that are no number compilers store as one: a small
                // integer, a NaN with a payload.
                Op::Const(constant) if !plain_number(constant.get(), bits) => {
                    lane = None;
                    false
                }
                Op::Const(_) => true,
                Op::Load { addr, .. } if source == v => {
                    self.lanes.moves.push((source, read));
                    if let Some(from) = self.lane_place(source, bits, addr) {
                        lane = lane.or(self.moved_lane(from));
                    }
                    true
                }
                Op::Ext {
                    signed: false,
                    v: load,
                } if source != v && self.bits(load) == bits => match self.function.value(load).op {
                    Op::Load { addr, .. } if self.tree.var(load).is_none() => {
                        self.lanes.moves.push((load, read));
                        if let Some(from) = self.lane_place(load, bits, addr) {
                            lane = lane.or(self.moved_lane(from));
                        }
                        true
                    }
                    _ => false,
                },
                _ => false,
            }
        };
        if moved {
            self.lanes.moves.push((id, LaneRead::Moved(bits)));
        }
        (mark, lane.filter(|&lane| lane == bits))
    }

    /// The register `v` and its low lane, where `id` is that lane read in
    /// place and `v` prints as one: a variable that holds the lane alone, a
    /// parameter declared `float` or `double`, a sign change or absolute
    /// value of a lane.
    pub(super) fn narrowed_lane(&self, id: ValueId) -> Option<(ValueId, u16)> {
        let bits = self.bits(id);
        let Op::Extract { lo: 0, v } = self.function.value(id).op else {
            return None;
        };
        if self.bits(v) != 128 || !self.floats {
            return None;
        }
        let lane = match (self.tree.var(v), &self.function.value(v).op) {
            (Some(var), _) => self.float_vars.get(var as usize).copied().flatten(),
            (None, &Op::LiveIn(var)) => self.scalar_param(var),
            (None, _) => crate::decompile::calls::sign_idiom(self.function, v)
                .map(|(_, _, lane)| lane.bits()),
        }?;
        (lane == bits).then_some((v, bits))
    }

    /// Whether the variable `var` may be declared as a lane at all: an
    /// integer variable that no other layer gives a type, assigned by
    /// expressions and copies, or, 128 bits wide, by what a call left in
    /// an XMM register. With the one lane it can be, where a packed
    /// conversion assigns it: the scalar conversion of the low lane.
    fn lane_eligible(&self) -> (Vec<bool>, Vec<Option<u16>>) {
        let function = self.function;
        let mut only = vec![None; self.tree.vars.len()];
        let mut eligible: Vec<bool> = self
            .tree
            .vars
            .iter()
            .enumerate()
            .map(|(var, info)| {
                let index = var as VarIx;
                info.class == Class::Int
                    && matches!(info.bits, 32 | 64 | 128)
                    && self.memcmp_vars.get(var) != Some(&true)
                    && !self.auto_vars.contains(&index)
                    && self.types.and_then(|types| types.var_type(index)).is_none()
                    && match self.decls.var(index) {
                        None
                        | Some(
                            crate::decompile::inferred_types::Decl::Int32
                            | crate::decompile::inferred_types::Decl::Int64,
                        ) => true,
                        Some(crate::decompile::inferred_types::Decl::Uint(bits)) => {
                            bits == info.bits
                        }
                        _ => false,
                    }
            })
            .collect();
        for id in 0..function.values.len() as ValueId {
            let Some(var) = self.tree.var(id) else {
                continue;
            };
            let value = function.value(id);
            let assigned = match value.op {
                Op::CallResult {
                    loc: RetLoc::Live(_),
                    ..
                } => value.bits == 128,
                Op::Result { .. } => {
                    match crate::decompile::calls::packed_conversion(function, id) {
                        Some((_, _, to)) if value.bits == 128 => {
                            only[var as usize] = Some(to);
                            true
                        }
                        _ => false,
                    }
                }
                Op::CallResult { .. } => false,
                _ => !function.atomics.iter().any(|form| form.old == Some(id)),
            };
            if !assigned {
                eligible[var as usize] = false;
            }
        }
        (eligible, only)
    }

    /// The low lane an operation gives `id`, a lane or a register: a scalar
    /// instruction's result, a sign change or an absolute value, a parameter
    /// declared `float` or `double`.
    fn given_lane(&self, id: ValueId) -> Option<u16> {
        let function = self.function;
        if let Some(bits) =
            float::lane_bits(function, id).or_else(|| float::taken_lane(function, id))
        {
            return Some(bits);
        }
        if let Some(bits) = self.loaded_number(id) {
            return Some(bits);
        }
        if self.bits(id) != 128 {
            return None;
        }
        match function.value(id).op {
            Op::Insert { lo: 0, v, .. } | Op::Ext { signed: false, v } => {
                float::lane_bits(function, v)
            }
            Op::LiveIn(var) => self.scalar_param(var),
            Op::Result { .. } => {
                crate::decompile::calls::packed_conversion(function, id).map(|(_, _, to)| to)
            }
            _ => crate::decompile::calls::sign_idiom(function, id).map(|(_, _, lane)| lane.bits()),
        }
    }

    /// The lane `id` is, alone or with zeros above it, where MOVSS or MOVSD
    /// loads it from read-only data and it is an ordinary number other than
    /// zero: compilers keep `float` and `double` constants so, and put an
    /// integer into the instruction that stores it.
    fn loaded_number(&self, id: ValueId) -> Option<u16> {
        let function = self.function;
        let load = match function.value(id).op {
            Op::Ext { signed: false, v } if self.tree.var(v).is_none() => v,
            _ => id,
        };
        let value = function.value(load);
        if !matches!(value.op, Op::Load { .. }) {
            return None;
        }
        let constant = *function.read_only.get(&load)?;
        (constant != 0
            && super::vector::ordinary_number(constant, value.bits)
            && self.vector_register_load(value.origin) == Some(Some(value.bits)))
        .then_some(value.bits)
    }

    /// The lane of the XMM0 `id` a call left that this function stores with
    /// MOVSS or MOVSD. The width alone is no proof: the low lane of a returned
    /// `__m128i` is as wide, and compilers store it with MOVD or MOVQ. A
    /// `float` result stored at once shows no other sign of its type. Where
    /// the code of a direct callee leaves a number of the other width
    /// (`Function::scalar_results`), a part of that number is stored.
    fn returned_lane(&self, id: ValueId, stored: &[(ValueId, u16)]) -> Option<u16> {
        let function = self.function;
        let Op::CallResult {
            call,
            loc: RetLoc::Live(register),
        } = function.value(id).op
        else {
            return None;
        };
        let Op::Call(site) = &function.value(call).op else {
            return None;
        };
        let &(_, bits) = stored.iter().find(|&&(from, _)| from == id)?;
        let other = match site.target {
            crate::decompile::hir::Target::Direct { address } => {
                let mut left = (function.scalar_results.iter())
                    .filter(|(callee, _)| *callee == address)
                    .peekable();
                left.peek().is_some() && !left.any(|&(_, lane)| lane == bits)
            }
            _ => false,
        };
        (function.var_name(register) == "xmm0" && !other).then_some(bits)
    }

    /// The registers whose low lane MOVSS or MOVSD stores, with its width, and
    /// those returned as the `float` or `double` the prototype states.
    fn scalar_stores(&self) -> Vec<(ValueId, u16)> {
        let function = self.function;
        let returned = crate::decompile::emit::stated_bits(function)
            .into_iter()
            .flat_map(|bits| {
                function.blocks.iter().filter_map(move |block| {
                    let crate::decompile::hir::Terminator::Return { values, .. } = &block.term
                    else {
                        return None;
                    };
                    crate::decompile::emit::float_returned(function, values).map(|id| (id, bits))
                })
            });
        (0..function.values.len() as ValueId)
            .filter_map(|store| self.scalar_store(store))
            .filter(|&(from, _)| matches!(function.value(from).op, Op::CallResult { .. }))
            .chain(returned)
            .collect()
    }

    /// The register whose low lane MOVSS or MOVSD stores at `store`, and the
    /// width of the lane.
    pub(super) fn scalar_store(&self, store: ValueId) -> Option<(ValueId, u16)> {
        let value = self.function.value(store);
        let Op::Store { v, .. } = value.op else {
            return None;
        };
        let Op::Extract { lo: 0, v: from } = self.function.value(v).op else {
            return None;
        };
        let bits = self.bits(v);
        let mnemonic = match bits {
            32 => iced_x86::Mnemonic::Movss,
            64 => iced_x86::Mnemonic::Movsd,
            _ => return None,
        };
        if self.bits(from) != 128 {
            return None;
        }
        let instructions = self.instructions(value.origin)?;
        (!instructions.is_empty()
            && instructions
                .iter()
                .all(|instruction| instruction.mnemonic() == mnemonic))
        .then_some((from, bits))
    }

    /// The lane types the reads of this printing call for, or `None` where
    /// they are the ones it was printed with.
    pub(super) fn lane_types(&self) -> Option<LaneVars> {
        if !self.floats || self.lanes.vars.is_empty() {
            return None;
        }
        let uses = &self.lanes.vars;
        let vars = self.tree.vars.len();
        let bits = |node: usize| match self.tree.vars.get(node) {
            Some(info) => info.bits,
            None => self.lanes.places[node - vars].1,
        };
        let mut refused = match &self.vectors.lanes {
            Some(lanes) => lanes.refused.clone(),
            None => vec![false; vars],
        };
        // The operations' own types; a variable of a register's 128 bits
        // never has one of them.
        let own = |var: usize| {
            self.own_lanes
                .get(var)
                .copied()
                .flatten()
                .filter(|_| bits(var) != 128)
        };
        let mut lane: Vec<Option<u16>> = (0..uses.len()).map(own).collect();
        let (eligible, only) = self.lane_eligible();
        let mut candidate: Vec<bool> = (0..uses.len())
            .map(|node| {
                if node >= vars {
                    // Most of what the text does with it is a lane's; the
                    // rest converts. Pointers point to lanes only where
                    // nothing of that width is read or written otherwise.
                    // Bytes of the frame have no declaration that would
                    // settle a tie: they stay integers.
                    let (lanes, other) = (uses[node].lanes, uses[node].other);
                    return matches!(bits(node), 32 | 64)
                        && match self.lanes.places[node - vars].0 {
                            LanePlace::Pointee(..) => other == 0,
                            LanePlace::Frame(..) => other == 0 || lanes > other,
                            _ => lanes >= other,
                        };
                }
                // A variable of the lane's own width that more readers take
                // as a number than not is one, and the others convert it.
                let (lanes, other) = (uses[node].lanes, uses[node].other);
                lane[node].is_none()
                    && eligible[node]
                    && !refused[node]
                    && !uses[node].replaced
                    && (other == 0 || bits(node) != 128 && lanes > other)
            })
            .collect();
        // Pointers to elements most of which are lanes by their own accesses
        // point to lanes, and the others convert. They say nothing about
        // what is moved from or to them.
        let mixed: Vec<(LanePlace, u16)> = (vars..uses.len())
            .filter_map(|node| {
                let (place, bits) = self.lanes.places[node - vars];
                let uses = &uses[node];
                (matches!(place, LanePlace::Pointee(..))
                    && uses.lane == Some(bits)
                    && uses.other > 0
                    && uses.lanes > uses.other + uses.moves)
                    .then_some((place, bits))
            })
            .collect();
        // The lanes operations give.
        let stored = self.scalar_stores();
        let mut given: Vec<Option<u16>> = vec![None; uses.len()];
        for id in 0..self.function.values.len() as ValueId {
            let Some(var) = self.tree.var(id) else {
                continue;
            };
            let lane = match &self.function.value(id).op {
                // What a path assigns in place.
                Op::Phi { inputs, .. } => inputs
                    .iter()
                    .filter(|&&(_, input)| self.tree.var(input).is_none())
                    .find_map(|&(_, input)| self.given_lane(input)),
                _ => self
                    .given_lane(id)
                    .or_else(|| self.returned_lane(id, &stored)),
            };
            if let Some(bits) = lane {
                given[var as usize] = Some(bits);
            }
        }
        // What this printing already declared a register's lane by the values
        // moved into it: an assignment prints them as numbers now and shows no
        // move.
        let held = |var: usize| {
            self.vectors
                .lanes
                .as_ref()
                .and_then(|lanes| lanes.vars.get(var).copied().flatten())
                .filter(|_| bits(var) == 128)
        };
        loop {
            // Some reader or writer shows the type, through copies.
            let mut next: Vec<Option<u16>> = (0..uses.len())
                .map(|var| {
                    own(var).or_else(|| {
                        candidate[var]
                            .then(|| uses[var].lane.or(given[var]).or(held(var)))
                            .flatten()
                    })
                })
                .collect();
            let fits = |var: usize, lane: u16| bits(var) == lane || bits(var) == 128;
            loop {
                let mut changed = false;
                for var in 0..uses.len() {
                    for &to in &uses[var].into {
                        let to = to as usize;
                        match (next[var], next[to]) {
                            (None, Some(lane)) if candidate[var] && fits(var, lane) => {
                                next[var] = Some(lane);
                                changed = true;
                            }
                            (Some(lane), None) if candidate[to] && fits(to, lane) => {
                                next[to] = Some(lane);
                                changed = true;
                            }
                            _ => {}
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
            let holds = |var: usize| {
                let Some(lane) = next[var] else {
                    return false;
                };
                let same = |to: VarIx| next[to as usize] == Some(lane);
                fits(var, lane)
                    && only.get(var).copied().flatten().is_none_or(|to| to == lane)
                    && (bits(var) != 128
                        || (matches!(lane, 32 | 64)
                            && uses[var].moved.iter().all(|&moved| moved == lane)
                            && uses[var].upper.iter().all(|&to| same(to))
                            && uses[var]
                                .into
                                .iter()
                                .all(|&to| bits(to as usize) == lane || same(to))))
            };
            let kept: Vec<bool> = (0..uses.len())
                .map(|var| candidate[var] && holds(var))
                .collect();
            if kept == candidate {
                for (slot, next) in lane.iter_mut().zip(&next) {
                    *slot = *next;
                }
                break;
            }
            candidate = kept;
        }
        // A register's variable this printing already held as its lane and
        // that a reader takes whole.
        for var in 0..vars {
            let held = self.float_vars.get(var).copied().flatten().is_some();
            if held && lane[var].is_none() {
                refused[var] = true;
            }
        }
        let mut places: std::collections::BTreeMap<LanePlace, u16> = self
            .lanes
            .places
            .iter()
            .zip(&lane[vars..])
            .filter_map(|(&(place, _), lane)| Some((place, (*lane)?)))
            .collect();
        self.element_structures(&mut places);
        places.extend(mixed.iter().copied());
        lane.truncate(vars);
        let lanes = LaneVars {
            vars: lane,
            places,
            mixed: mixed.into_iter().map(|(place, _)| place).collect(),
            refused,
        };
        let same = match &self.vectors.lanes {
            Some(own) => *own == lanes,
            None => self.float_vars == lanes.vars && lanes.places.is_empty(),
        };
        (!same).then_some(lanes)
    }

    /// Whether every register this printing holds as its low lane was read
    /// for that lane alone.
    pub(super) fn lanes_hold(&self) -> bool {
        let Some(printed) = &self.vectors.lanes else {
            return true;
        };
        match self.lane_types() {
            None => true,
            Some(lanes) => (0..printed.vars.len()).all(|var| {
                self.tree.vars[var].bits != 128
                    || printed.vars[var].is_none()
                    || lanes.vars[var] == printed.vars[var]
            }),
        }
    }
}
