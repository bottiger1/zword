//! Structures recovered from use (semantic profiles with
//! `PassSet::STRUCT_TYPES`, the twin at id offset 0x40000000 applied last;
//! docs/pseudocode-semantics.md "Struct types").
//!
//! The analysis half of the layer, a child of `inferred_types` that runs on
//! the same candidates as its pointers (64-bit variables and header
//! parameters no other rule types) before them. The printing half is a few
//! hooks in `emit_text.rs` and `emit_text_inferred.rs`.
//!
//! Variables and parameters a join connects form a group, as for typed
//! pointers. A group is declared a pointer to a structure of the function,
//! `struct s_<entry>_<n> *`, when:
//!
//! - every read of each member is the address of a load or store (offset
//!   0), a constant step whose every reader is the address of a load or
//!   store (offset k), a call argument, a comparison with 0, a join into
//!   the group (or a join the text never prints), or a read the printer
//!   converts to an integer where it stands (`(uint64_t)p`, which costs a
//!   cast); any other arithmetic on the pointer (a step by a variable, a
//!   step kept in a variable, a step passed on as a pointer, a mask, a
//!   subtraction of another pointer) leaves the group as it is;
//! - every assignment of a member is a join of the group, 0, or an integer
//!   value given under a cast (`(struct s_1 *)f(x)`, which costs one);
//! - the accesses are integers of 8, 16, 32 or 64 bits at two or more
//!   distinct offsets from 0 to 0xffff, one width at each offset, each
//!   offset a multiple of its width (C's natural alignment, so the layout
//!   below needs no packing), and no two fields overlap. Under the
//!   cast-types layer other loads and stores at constant offsets (vectors, a
//!   copy of two fields at once, one byte of a word) print through a cast of
//!   the address (`*(uint128_t*)&p->field_10`), and of overlapping accesses
//!   the fields are the ones most of them are;
//! - the accesses save more casts than the reads and assignments cost.
//!
//! The layout declares a field `uintN_t field_<offset>` at each accessed
//! offset with the access's width, and `uint8_t pad_<offset>[n]` arrays for
//! the bytes between, so every field sits at the byte offset the
//! instructions use: `p->field_10` is the N-bit load or store at `p + 0x10`
//! the text printed before. A 64-bit field every load of which is a member
//! of one structure pointer group (kept in its variable) and every store
//! of which stores a member of that group or 0 is declared a pointer to
//! that structure (`struct s_1 *field_8;`), so a list's `next` reads
//! without a cast; such fields are found with the groups, which they may
//! make worth their casts, until nothing changes. The layout is inferred
//! from the accesses of one function; it says nothing about the bytes no
//! access reads, and two functions' structures are never merged.

use std::collections::{BTreeMap, HashMap};

use super::{Decl, Inferred, Owner, Pass, Stepped, User, find};
use crate::decompile::hir::{Class, Op, Pred, RetLoc, ValueId};

/// Structures per function.
pub const MAX_STRUCTS: usize = 32;
/// Fields per structure.
pub const MAX_FIELDS: usize = 64;
/// The end of the highest field (exclusive).
const MAX_OFFSET: i64 = 0x10000;
/// Rounds of the pointer-field search.
const MAX_ROUNDS: usize = 8;

/// A structure the layer declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructDef {
    /// `s_<entry>_<n>`.
    pub name: String,
    /// The fields in offset order; none overlap.
    pub fields: Vec<StructField>,
    /// Loads and stores printed as fields.
    pub accesses: usize,
    /// The size of an object of the structure, where it is known: a frame
    /// object's bytes, padded after its last field.
    pub size: Option<u64>,
}

/// A field: an integer of `bits` at `offset` bytes, or a pointer to the
/// structure `pointee` (64 bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StructField {
    pub offset: u64,
    pub bits: u16,
    pub pointee: Option<u16>,
}

impl StructField {
    pub fn name(&self) -> String {
        format!("field_{:x}", self.offset)
    }
}

fn size_literal(bytes: u64) -> String {
    if bytes < 10 {
        bytes.to_string()
    } else {
        format!("{bytes:#x}")
    }
}

impl StructDef {
    /// The definition, one line each: `struct s_1 {`, the padding and the
    /// fields, `};`. `all` names the structures pointer fields point to.
    pub fn definition(&self, all: &[StructDef]) -> Vec<String> {
        let mut lines = vec![format!("struct {} {{", self.name)];
        let mut at = 0u64;
        for field in &self.fields {
            if field.offset > at {
                lines.push(format!(
                    "    uint8_t pad_{:x}[{}];",
                    at,
                    size_literal(field.offset - at)
                ));
            }
            lines.push(format!("    {}{};", field_type(field, all), field.name()));
            at = field.offset + u64::from(field.bits / 8);
        }
        if let Some(size) = self.size.filter(|&size| size > at) {
            lines.push(format!(
                "    uint8_t pad_{:x}[{}];",
                at,
                size_literal(size - at)
            ));
        }
        lines.push("};".to_owned());
        lines
    }
}

/// A field's type as a declaration spells it before the name.
fn field_type(field: &StructField, all: &[StructDef]) -> String {
    match field.pointee.and_then(|index| all.get(usize::from(index))) {
        Some(pointee) => format!("struct {} *", pointee.name),
        None => format!("uint{}_t ", field.bits),
    }
}

/// One field access of a node: offset, width, the address value, the
/// pointer it is relative to, and the load or store.
#[derive(Debug, Clone, Copy)]
struct Access {
    offset: i64,
    bits: u16,
    address: ValueId,
    base: ValueId,
    access: ValueId,
}

#[derive(Debug, Default, Clone)]
struct Evidence {
    accesses: Vec<Access>,
    /// Accesses at constant offsets that no field can be: vectors.
    wide: Vec<Access>,
    /// Constant steps passed to calls: each costs a cast unless a field
    /// starts there (`f(&p->field_10)`).
    passed: Vec<Access>,
    /// Joins that read a step, and steps variables hold, by node: a walk
    /// over an array where it is one of the group.
    walks: Vec<usize>,
    costs: usize,
    /// Assignments of a member from a load, each costing a cast unless
    /// the load is of a field that points to the group's structure.
    loads: Vec<ValueId>,
    /// Stores of a member as a value, each costing a cast unless the store
    /// is to a field that points to the group's structure.
    stores: Vec<ValueId>,
    refused: Option<&'static str>,
}

impl Evidence {
    /// The first reason the group cannot be a structure pointer.
    fn refuse(&mut self, reason: &'static str) {
        self.refused.get_or_insert(reason);
    }
}

/// Why a group is no structure pointer, on standard error when
/// `ZWORD_STRUCT_DEBUG` is set (a development aid; the text is unchanged).
fn debug(entry: u64, names: &[String], reason: &str) {
    if std::env::var_os("ZWORD_STRUCT_DEBUG").is_some() {
        eprintln!("struct-types {entry:#x} [{}]: {reason}", names.join(", "));
    }
}

/// Which groups a search for structures takes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Search {
    /// Pointers no other pointer steps to.
    Plain,
    /// Also steps of another pointer and pointers stepped by a variable
    /// (cast-types layer), where some accesses of one width move a scalar
    /// `float` and others do not: a pointer to an element of that width
    /// would need a cast for each of the former.
    Mixed,
    /// Those of any accesses, among what the pointer rule leaves.
    Rest,
}

/// A group whose accesses lay out as a structure.
struct Candidate {
    root: usize,
    fields: Vec<StructField>,
    /// The accesses that print as one of the fields.
    direct: usize,
    evidence: Evidence,
}

impl Pass<'_> {
    /// Whether the fields of a group are of one width, some of them scalar
    /// `float`s and some not, with more accesses of the former than casts
    /// the structure costs.
    fn mixed(&self, group: &Evidence, fields: &[StructField]) -> bool {
        let floats = |field: &StructField| {
            group
                .accesses
                .iter()
                .filter(|access| {
                    access.offset == field.offset as i64 && self.moves_lane(access.access)
                })
                .count()
        };
        let counts: Vec<usize> = fields.iter().map(floats).collect();
        fields.iter().all(|field| field.bits == fields[0].bits)
            && counts.contains(&0)
            && counts.iter().sum::<usize>() > group.costs
    }

    /// Whether the join `phi` is printed nowhere: no variable holds it and
    /// nothing the text prints reads it, or only further such joins.
    fn unprinted_join(&self, phi: ValueId, depth: usize) -> bool {
        if depth > 8 || self.tree.var(phi).is_some() {
            return false;
        }
        self.printed
            .get(&phi)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .all(|&user| match user {
                User::Value(next) => {
                    matches!(self.function.value(next).op, Op::Phi { .. })
                        && self.unprinted_join(next, depth + 1)
                }
                _ => false,
            })
    }

    /// The width of an integer load or store of 8 to 64 bits at `address`
    /// by `access`.
    fn field_width(&self, access: ValueId, address: ValueId) -> Option<u16> {
        let width = self.access_width(access, address)?;
        let value = match self.function.value(access).op {
            Op::Load { .. } => self.function.value(access),
            Op::Store { v, .. } => self.function.value(v),
            _ => return None,
        };
        (value.class == Class::Int && matches!(width, 8 | 16 | 32 | 64)).then_some(width)
    }

    /// The width of a load or store at `address` by `access` that is no
    /// field: the cast-types layer prints it through a cast of the address.
    fn wide_access(&self, access: ValueId, address: ValueId) -> Option<u16> {
        self.casts
            .then(|| self.access_width(access, address))
            .flatten()
            .filter(|&bits| bits == 128)
    }

    /// What one node's members say about a structure pointer.
    fn struct_evidence(
        &self,
        owner: Owner,
        values: &[ValueId],
        index: usize,
        node_of: &HashMap<ValueId, usize>,
        links: &mut Vec<(usize, usize)>,
        late: bool,
    ) -> Evidence {
        let function = self.function;
        let mut ev = Evidence::default();
        for &member in values {
            // Assignments.
            if let Owner::Var(_) = owner {
                match &function.value(member).op {
                    Op::Phi { inputs, .. } => {
                        for &(_, input) in inputs.iter() {
                            match node_of.get(&input) {
                                Some(&other) => links.push((other, index)),
                                None if self.constant(input) == Some(0) => {}
                                None if self.low(input) => {
                                    ev.refuse("assigned a parameter of 32 bits");
                                }
                                None if self.integer(input) => ev.costs += 1,
                                None => ev.refuse("assigned a value that is no integer"),
                            }
                        }
                    }
                    Op::Load { .. } if function.value(member).bits == 64 => {
                        ev.costs += 1;
                        ev.loads.push(member);
                    }
                    Op::CallResult {
                        loc: RetLoc::Integer(_),
                        ..
                    } => ev.costs += 1,
                    // A step of another node is pointer arithmetic.
                    Op::Bin(_, a, b) if node_of.contains_key(a) || node_of.contains_key(b) => {
                        if late {
                            ev.costs += 1;
                            ev.walks
                                .extend([a, b].into_iter().filter_map(|id| node_of.get(id)));
                        } else {
                            ev.refuse("assigned a step of another pointer");
                        }
                    }
                    _ if self.integer(member) => ev.costs += 1,
                    _ => ev.refuse("assigned a value that is no integer"),
                }
            }
            // Reads.
            for &user in self.printed.get(&member).map_or(&[][..], Vec::as_slice) {
                let reader = match user {
                    User::Argument => continue,
                    User::Whole(_) => {
                        ev.costs += 1;
                        continue;
                    }
                    User::Value(reader) => reader,
                };
                if let Some(bits) = self.field_width(reader, member) {
                    ev.accesses.push(Access {
                        offset: 0,
                        bits,
                        address: member,
                        base: member,
                        access: reader,
                    });
                    continue;
                }
                if let Some(bits) = self.wide_access(reader, member) {
                    ev.wide.push(Access {
                        offset: 0,
                        bits,
                        address: member,
                        base: member,
                        access: reader,
                    });
                    continue;
                }
                match &function.value(reader).op {
                    Op::Cmp {
                        pred: Pred::Eq | Pred::Ne,
                        a,
                        b,
                    } if self.constant(if *a == member { *b } else { *a }) == Some(0) => {}
                    Op::Call(_) => {
                        if !self.passes(reader, member) {
                            ev.refuse("called through");
                        }
                    }
                    Op::Phi { .. } => match node_of.get(&reader) {
                        Some(&other) => links.push((index, other)),
                        // A join the text never shows (the state a return
                        // keeps for a callee-saved register).
                        None if self.unprinted_join(reader, 0) => {}
                        None => ev.refuse("joined into a value outside the group"),
                    },
                    Op::Store { v, addr, .. } if *v == member && *addr != member => {
                        ev.costs += 1;
                        ev.stores.push(reader);
                    }
                    Op::Bin(..) => {
                        let step = self.step_of(reader, member, node_of);
                        let Some(Stepped::Bytes(offset)) = step else {
                            if late {
                                ev.costs += 1;
                                ev.walks.extend(node_of.get(&reader));
                            } else {
                                ev.refuse("in arithmetic other than a constant step");
                            }
                            continue;
                        };
                        if node_of.contains_key(&reader) || self.tree.var(reader).is_some() {
                            if late {
                                ev.costs += 1;
                                ev.walks.extend(node_of.get(&reader));
                            } else {
                                ev.refuse("a step kept in a variable");
                            }
                            continue;
                        }
                        // Every reader of the step is the address of an
                        // access: a field.
                        let readers = self.printed.get(&reader).map_or(&[][..], Vec::as_slice);
                        if readers.is_empty() {
                            ev.refuse("a step nothing reads");
                        }
                        for &next in readers {
                            let at = |bits, access| Access {
                                offset,
                                bits,
                                address: reader,
                                base: member,
                                access,
                            };
                            let access = match next {
                                User::Value(access) => access,
                                User::Argument if self.casts => {
                                    ev.passed.push(at(0, reader));
                                    continue;
                                }
                                User::Whole(_) if self.casts => {
                                    ev.costs += 1;
                                    continue;
                                }
                                _ => {
                                    ev.refuse("a step passed on whole");
                                    continue;
                                }
                            };
                            if let Some(bits) = self.field_width(access, reader) {
                                ev.accesses.push(at(bits, access));
                            } else if let Some(bits) = self.wide_access(access, reader) {
                                ev.wide.push(at(bits, access));
                            } else if !self.casts {
                                ev.refuse("a step read other than as an address");
                            } else if self.passes(access, reader) {
                                // The argument of the call is counted.
                            } else {
                                // Read as an integer.
                                ev.costs += 1;
                                ev.walks.extend(node_of.get(&access));
                            }
                        }
                    }
                    // Any other read takes the pointer as an integer.
                    _ => ev.costs += 1,
                }
            }
        }
        ev
    }

    /// The layout of a group's accesses, or why there is none. `mixed`
    /// takes accesses that overlap (a copy of two numbers at once, one byte
    /// of a word): the fields are those most accesses are, then the most
    /// fields, then the most bytes, and the rest print through a cast of the
    /// address.
    fn layout(accesses: &[Access], mixed: bool) -> Result<Vec<StructField>, &'static str> {
        let mut layout: BTreeMap<(i64, u16), usize> = BTreeMap::new();
        for access in accesses {
            let bytes = i64::from(access.bits / 8);
            if access.offset < 0 || access.offset + bytes > MAX_OFFSET || access.offset % bytes != 0
            {
                if mixed {
                    continue;
                }
                return Err("an offset out of range or not a multiple of its width");
            }
            *layout.entry((access.offset, access.bits)).or_default() += 1;
        }
        // By their ends: the best choice among the first n is the best one
        // without the last, or the last over the best that ends below it.
        let mut spans: Vec<(i64, i64, u16, usize)> = layout
            .iter()
            .map(|(&(offset, bits), &count)| (offset + i64::from(bits / 8), offset, bits, count))
            .collect();
        spans.sort_unstable();
        let mut best = vec![(0usize, 0usize, 0u32)];
        let mut below = Vec::new();
        for (index, &(_, start, bits, count)) in spans.iter().enumerate() {
            let fits = spans[..index].partition_point(|&(end, ..)| end <= start);
            let (accesses, fields, bytes) = best[fits];
            let with = (accesses + count, fields + 1, bytes + u32::from(bits));
            below.push((fits, with > best[index]));
            best.push(with.max(best[index]));
        }
        let mut fields = Vec::new();
        let mut at = spans.len();
        while at > 0 {
            let (fits, taken) = below[at - 1];
            if taken {
                let (_, start, bits, _) = spans[at - 1];
                fields.push(StructField {
                    offset: start as u64,
                    bits,
                    pointee: None,
                });
                at = fits;
            } else {
                at -= 1;
            }
        }
        fields.reverse();
        if !mixed && fields.len() < layout.len() {
            return Err("fields overlap");
        }
        if fields.len() < 2 {
            return Err("fewer than two offsets");
        }
        if fields.len() > MAX_FIELDS {
            return Err("too many fields");
        }
        Ok(fields)
    }

    /// The groups of `nodes` printed as pointers to structures; their
    /// structures, field addresses and declarations go to `inferred`. The
    /// owners typed are returned so the pointer rule skips them. `late` is
    /// the second search, among what the pointer rule leaves: there the
    /// pointer may be a step of another one, or be stepped by a variable, as
    /// long as no step leads back into its group (a walk over an array).
    pub(super) fn structs(
        &self,
        nodes: &[(Owner, Vec<ValueId>)],
        entry: u64,
        search: Search,
        inferred: &mut Inferred,
    ) -> Vec<(Owner, usize)> {
        let function = self.function;
        let late = search != Search::Plain;
        let mut node_of: HashMap<ValueId, usize> = HashMap::new();
        for (index, (_, values)) in nodes.iter().enumerate() {
            for &value in values {
                node_of.insert(value, index);
            }
        }
        let mut links: Vec<(usize, usize)> = Vec::new();
        let evidence: Vec<Evidence> = nodes
            .iter()
            .enumerate()
            .map(|(index, (owner, values))| {
                self.struct_evidence(*owner, values, index, &node_of, &mut links, late)
            })
            .collect();
        let mut parent: Vec<usize> = (0..nodes.len()).collect();
        for &(a, b) in &links {
            let (x, y) = (find(&mut parent, a), find(&mut parent, b));
            if x != y {
                parent[x.max(y)] = x.min(y);
            }
        }
        // Groups in the order of their first node.
        let mut roots: Vec<usize> = Vec::new();
        let mut groups: HashMap<usize, Evidence> = HashMap::new();
        for (index, ev) in evidence.into_iter().enumerate() {
            let root = find(&mut parent, index);
            if !roots.contains(&root) {
                roots.push(root);
            }
            let group = groups.entry(root).or_default();
            group.accesses.extend(ev.accesses);
            group.wide.extend(ev.wide);
            group.passed.extend(ev.passed);
            let walk = ev.walks.iter().any(|&node| find(&mut parent, node) == root);
            if walk {
                group.refuse("steps to its next element");
            }
            group.loads.extend(ev.loads);
            group.stores.extend(ev.stores);
            group.costs += ev.costs;
            group.refused = group.refused.or(ev.refused);
        }
        let names = |parent: &[usize], root: usize| -> Vec<String> {
            let mut parent = parent.to_vec();
            nodes
                .iter()
                .enumerate()
                .filter(|&(index, _)| find(&mut parent, index) == root)
                .map(|(_, (owner, _))| match owner {
                    Owner::Var(var) => format!("var {var}"),
                    Owner::Param(register) => function.var_name(*register),
                })
                .collect()
        };
        // The groups whose accesses lay out as a structure.
        let mut candidates: Vec<Candidate> = Vec::new();
        for root in roots {
            let Some(mut group) = groups.remove(&root) else {
                continue;
            };
            let laid = match group.refused {
                Some(reason) => Err(reason),
                None => Self::layout(&group.accesses, self.casts),
            };
            match laid {
                Ok(fields) if search == Search::Mixed && !self.mixed(&group, &fields) => {}
                Ok(fields) => {
                    let steps = group.passed.iter().filter(|step| {
                        !fields
                            .iter()
                            .any(|field| field.offset as i64 == step.offset)
                    });
                    group.costs += steps.count();
                    candidates.push(Candidate {
                        root,
                        direct: group
                            .accesses
                            .iter()
                            .filter(|access| {
                                fields.iter().any(|field| {
                                    field.offset as i64 == access.offset
                                        && field.bits == access.bits
                                })
                            })
                            .count(),
                        fields,
                        evidence: group,
                    });
                }
                Err(reason) => {
                    if group.accesses.len() >= 2 {
                        debug(entry, &names(&parent, root), reason);
                    }
                }
            }
        }
        let candidate_of: HashMap<usize, usize> = candidates
            .iter()
            .enumerate()
            .map(|(index, candidate)| (candidate.root, index))
            .collect();
        let group_of = |value: ValueId, parent: &mut Vec<usize>| -> Option<usize> {
            let &node = node_of.get(&value)?;
            candidate_of.get(&find(parent, node)).copied()
        };
        // The candidate and offset of every field address.
        let mut field_of: HashMap<ValueId, (usize, i64)> = HashMap::new();
        for (index, candidate) in candidates.iter().enumerate() {
            for access in &candidate.evidence.accesses {
                field_of.insert(access.address, (index, access.offset));
            }
        }
        // Which candidates are structure pointers, and which 64-bit fields
        // point to one: each pointer field may save a candidate the casts
        // of its loads and stores.
        let mut alive = vec![true; candidates.len()];
        let mut pointees: HashMap<(usize, i64), usize> = HashMap::new();
        for _ in 0..MAX_ROUNDS {
            pointees.clear();
            for (index, candidate) in candidates.iter().enumerate() {
                if !alive[index] {
                    continue;
                }
                for field in candidate.fields.iter().filter(|field| field.bits == 64) {
                    let offset = field.offset as i64;
                    let mut target: Option<usize> = None;
                    let mut ok = true;
                    let mut loads = 0;
                    for access in candidate
                        .evidence
                        .accesses
                        .iter()
                        .filter(|access| access.offset == offset)
                    {
                        let group = match function.value(access.access).op {
                            Op::Load { .. } => {
                                loads += 1;
                                group_of(access.access, &mut parent)
                            }
                            Op::Store { v, .. } if self.constant(v) == Some(0) => continue,
                            Op::Store { v, .. } => group_of(v, &mut parent),
                            _ => None,
                        };
                        match group {
                            Some(group) if alive[group] && target.is_none_or(|t| t == group) => {
                                target = Some(group);
                            }
                            _ => ok = false,
                        }
                    }
                    if ok && loads > 0 {
                        if let Some(target) = target {
                            pointees.insert((index, offset), target);
                        }
                    }
                }
            }
            let mut next = alive.clone();
            for (index, candidate) in candidates.iter().enumerate() {
                if !alive[index] {
                    continue;
                }
                let ev = &candidate.evidence;
                let points_here = |address: ValueId| {
                    field_of
                        .get(&address)
                        .and_then(|key| pointees.get(key))
                        .is_some_and(|&target| target == index)
                };
                let saved = ev
                    .loads
                    .iter()
                    .filter(|&&load| match function.value(load).op {
                        Op::Load { addr, .. } => points_here(addr),
                        _ => false,
                    })
                    .count()
                    + ev.stores
                        .iter()
                        .filter(|&&store| match function.value(store).op {
                            Op::Store { addr, .. } => points_here(addr),
                            _ => false,
                        })
                        .count();
                if candidate.direct + saved <= ev.costs {
                    next[index] = false;
                    debug(
                        entry,
                        &names(&parent, candidate.root),
                        "the casts it needs outnumber the accesses",
                    );
                }
            }
            if next == alive {
                break;
            }
            alive = next;
        }
        // Number the structures in the order of their groups.
        let mut number: Vec<Option<usize>> = vec![None; candidates.len()];
        let mut numbered = inferred.structs.len();
        for (index, slot) in number.iter_mut().enumerate() {
            if alive[index] && numbered < MAX_STRUCTS {
                *slot = Some(numbered);
                numbered += 1;
            }
        }
        for (index, candidate) in candidates.iter().enumerate() {
            let Some(structure) = number[index] else {
                continue;
            };
            let fields = candidate
                .fields
                .iter()
                .map(|field| StructField {
                    pointee: pointees
                        .get(&(index, field.offset as i64))
                        .and_then(|&target| number[target])
                        .and_then(|target| u16::try_from(target).ok()),
                    ..*field
                })
                .collect();
            debug_assert_eq!(structure, inferred.structs.len());
            inferred.structs.push(StructDef {
                name: format!("s_{entry:x}_{}", structure + 1),
                fields,
                accesses: candidate.direct,
                size: None,
            });
            let evidence = &candidate.evidence;
            for access in evidence
                .accesses
                .iter()
                .chain(&evidence.wide)
                .chain(&evidence.passed)
            {
                if !(0..MAX_OFFSET).contains(&access.offset) {
                    continue;
                }
                inferred.fields.insert(
                    access.address,
                    (access.base, structure, access.offset as u64),
                );
            }
        }
        let mut typed: Vec<(Owner, usize)> = Vec::new();
        for (index, (owner, _)) in nodes.iter().enumerate() {
            let root = find(&mut parent, index);
            if let Some(&candidate) = candidate_of.get(&root)
                && let Some(structure) = number[candidate]
            {
                typed.push((*owner, structure));
            }
        }
        typed
    }
}

impl Inferred {
    /// The structure field an access of `bits` at `address` reads or
    /// writes: the pointer it is relative to, the structure and the field.
    pub fn struct_field(
        &self,
        address: ValueId,
        bits: u16,
    ) -> Option<(ValueId, usize, StructField)> {
        let &(base, index, offset) = self.fields.get(&address)?;
        let structure = self.structs.get(index)?;
        let field = structure
            .fields
            .iter()
            .find(|field| field.offset == offset && field.bits == bits)?;
        Some((base, index, *field))
    }

    /// The bytes of a structure at `address`: the pointer they are relative
    /// to, the structure, their offset and the field that starts there.
    pub fn struct_bytes(
        &self,
        address: ValueId,
    ) -> Option<(ValueId, usize, u64, Option<StructField>)> {
        let &(base, index, offset) = self.fields.get(&address)?;
        let structure = self.structs.get(index)?;
        let field = structure.fields.iter().find(|field| field.offset == offset);
        Some((base, index, offset, field.copied()))
    }

    /// The structure of a declaration, if it is one.
    pub fn structure(&self, decl: Decl) -> Option<&StructDef> {
        match decl {
            Decl::Struct(index) => self.structs.get(index as usize),
            _ => None,
        }
    }

    /// How a declaration is spelled: `struct s_1400010a0_1 *` for a pointer
    /// to a recovered structure.
    pub fn spelling(&self, decl: Decl) -> String {
        match self.structure(decl) {
            Some(structure) => format!("struct {} *", structure.name),
            None => decl.spelling(),
        }
    }

    /// The definition lines of a structure.
    pub fn definition(&self, structure: &StructDef) -> Vec<String> {
        structure.definition(&self.structs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_definition_pads_to_every_field_and_names_pointer_fields() {
        let node = StructDef {
            name: "s_1000_1".to_owned(),
            fields: vec![
                StructField {
                    offset: 0,
                    bits: 64,
                    pointee: Some(0),
                },
                StructField {
                    offset: 0xc,
                    bits: 32,
                    pointee: None,
                },
                StructField {
                    offset: 0x20,
                    bits: 8,
                    pointee: None,
                },
            ],
            accesses: 3,
            size: None,
        };
        let all = [node.clone()];
        assert_eq!(
            node.definition(&all),
            [
                "struct s_1000_1 {",
                "    struct s_1000_1 *field_0;",
                "    uint8_t pad_8[4];",
                "    uint32_t field_c;",
                "    uint8_t pad_10[0x10];",
                "    uint8_t field_20;",
                "};",
            ]
        );
    }
}
