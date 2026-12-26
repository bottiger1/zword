//! Which 32-bit variables and parameters read better as `int32_t` (the
//! cast-types layer; docs/pseudocode-semantics.md "Inferred types").
//!
//! The declaration never changes a value: a variable holds the same 32 bits
//! as `uint32_t` and as `int32_t`, every assignment converts to it by these
//! bits, and every read the printer computes unsigned is converted back
//! where it stands (`(uint32_t)v`, `CTy::I`). What it changes is the number
//! of casts, so it is chosen where the reads as a signed number (a signed
//! comparison, division, arithmetic shift, widening or conversion to a
//! floating-point number) outnumber those that need the cast back.
//!
//! Only reads listed in [`Pass::signed_read`] are known to be one or the
//! other; any other read leaves the variable as it is. Variables one of
//! which is copied to the other are declared alike or not at all.
//!
//! No operation becomes a signed one: C has no signed overflow and the code
//! wraps, so a sum, difference or product prints `v + 1u` or
//! `(uint32_t)v + w`, a negation `-(uint32_t)v`.

use super::*;

/// What the reads of one variable, or of a group of copies, say.
#[derive(Debug, Default, Clone, Copy)]
struct Reads {
    /// Reads that then need no `(int32_t)`.
    saved: usize,
    /// Reads that then need a `(uint32_t)`.
    casts: usize,
    /// A read not known to print the same value.
    refused: bool,
}

/// How a value of the variable's 32 bits is read.
enum Read {
    /// As a signed number.
    Signed,
    /// As an unsigned one: the printer converts it back.
    Unsigned,
    /// By its bits alone, or beside a literal that prints unsigned.
    Bits,
    /// Copied to variables.
    Copy(Vec<VarIx>),
    /// In a way not known here.
    Unknown,
}

impl Pass<'_> {
    /// The readers of `id` the text prints.
    fn printed_users(&self, id: ValueId) -> &[User] {
        self.printed.get(&id).map_or(&[][..], Vec::as_slice)
    }

    /// The members of `nodes` (32-bit variables and parameters, or wider
    /// ones only ever read cut to 32 bits, that would be `uint32_t`) to
    /// declare `int32_t`.
    pub(super) fn signed_owners(&self, nodes: &[(Owner, Vec<ValueId>)]) -> Vec<Owner> {
        let function = self.function;
        let mut node_of_var: HashMap<VarIx, usize> = HashMap::new();
        for (index, (owner, _)) in nodes.iter().enumerate() {
            if let Owner::Var(var) = owner {
                node_of_var.insert(*var, index);
            }
        }
        let mut parent: Vec<usize> = (0..nodes.len()).collect();
        let mut join = |a: usize, b: usize| {
            let (x, y) = (find(&mut parent, a), find(&mut parent, b));
            parent[x.max(y)] = x.min(y);
        };
        let mut refused = vec![false; nodes.len()];
        // Each value of 32 bits that prints as one of the nodes.
        let mut node_of: HashMap<ValueId, usize> = HashMap::new();
        for (index, (owner, members)) in nodes.iter().enumerate() {
            for &member in members {
                match function.value(member).bits {
                    32 => {
                        node_of.insert(member, index);
                        continue;
                    }
                    64 => {}
                    _ => {
                        refused[index] = true;
                        continue;
                    }
                }
                for &user in self.printed_users(member) {
                    let User::Value(reader) = user else {
                        refused[index] = true;
                        continue;
                    };
                    let value = function.value(reader);
                    let held = self.tree.var(reader);
                    match value.op {
                        Op::Phi { .. } => {
                            refused[index] |= held.is_some_and(|held| Owner::Var(held) != *owner);
                        }
                        Op::Extract { lo: 0, .. } if value.bits == 32 => match held {
                            // A copy to a variable of the 32 bits.
                            Some(held) => {
                                if let Some(&other) = node_of_var.get(&held) {
                                    join(index, other);
                                }
                            }
                            None => {
                                node_of.insert(reader, index);
                            }
                        },
                        Op::Extract { lo: 0, .. } if value.bits < 32 => {}
                        _ => refused[index] = true,
                    }
                }
            }
        }
        // The reads of each node.
        let mut reads: Vec<Reads> = vec![Reads::default(); nodes.len()];
        let mut times_printed: HashMap<ValueId, usize> = HashMap::new();
        for (&id, &index) in &node_of {
            for &user in self.printed_users(id) {
                let times = match user {
                    User::Value(reader) => self.times_printed(reader, &mut times_printed),
                    _ => 1,
                };
                match self.signed_read(id, user, &node_of_var) {
                    Read::Signed => reads[index].saved += times,
                    Read::Unsigned => reads[index].casts += times,
                    Read::Bits => {}
                    Read::Copy(vars) => {
                        for var in vars {
                            if let Some(&other) = node_of_var.get(&var) {
                                join(index, other);
                            }
                        }
                    }
                    Read::Unknown => refused[index] = true,
                }
            }
        }
        let root: Vec<usize> = (0..nodes.len())
            .map(|index| find(&mut parent, index))
            .collect();
        let mut groups: Vec<Reads> = vec![Reads::default(); nodes.len()];
        for (index, own) in reads.iter().enumerate() {
            let group = &mut groups[root[index]];
            group.saved += own.saved;
            group.casts += own.casts;
            group.refused |= refused[index];
        }
        nodes
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                let group = groups[root[*index]];
                !group.refused && group.saved > group.casts
            })
            .map(|(_, (owner, _))| *owner)
            .collect()
    }

    /// In how many places the text prints the operation `id`: once where a
    /// variable takes it, else once for each printed reader's.
    fn times_printed(&self, id: ValueId, known: &mut HashMap<ValueId, usize>) -> usize {
        const MANY: usize = 64;
        if self.tree.var(id).is_some() || matches!(self.function.value(id).op, Op::Phi { .. }) {
            return 1;
        }
        if let Some(&times) = known.get(&id) {
            return times;
        }
        let mut times = 0;
        for &user in self.printed_users(id) {
            times += match user {
                User::Value(reader) => self.times_printed(reader, known),
                _ => 1,
            };
        }
        let times = times.clamp(1, MANY);
        known.insert(id, times);
        times
    }

    /// Whether `op` beside a literal on its right prints that unsigned
    /// (`v + 1u`) instead of a cast of its left operand.
    fn literal_beside(&self, op: BinaryOp, right: ValueId) -> bool {
        matches!(
            op,
            BinaryOp::Add
                | BinaryOp::Subtract
                | BinaryOp::Multiply
                | BinaryOp::And
                | BinaryOp::Or
                | BinaryOp::Xor
        ) && self.tree.var(right).is_none()
            && self.constant(right).is_some()
    }

    /// Whether the text reads `wide`, 32 bits zero-extended, only as the
    /// left operand of operations with a literal printed at their low bits.
    fn cut_beside_literal(&self, wide: ValueId) -> bool {
        let function = self.function;
        let all = |id: ValueId, test: &dyn Fn(ValueId) -> bool| {
            let users = self.printed_users(id);
            self.tree.var(id).is_none()
                && !users.is_empty()
                && users
                    .iter()
                    .all(|&user| matches!(user, User::Value(reader) if test(reader)))
        };
        all(wide, &|operation| {
            matches!(function.value(operation).op, Op::Bin(op, a, b)
                if a == wide && a != b && self.literal_beside(op, b))
                && all(operation, &|cut| {
                    let value = function.value(cut);
                    value.bits <= 32 && matches!(value.op, Op::Extract { lo: 0, .. })
                })
        })
    }

    /// The variables of `words` that take `wide`, 32 bits zero-extended for
    /// a variable of 64 bits only ever read cut to 32, where nothing else
    /// reads it.
    fn copied_wide(&self, wide: ValueId, words: &HashMap<VarIx, usize>) -> Option<Vec<VarIx>> {
        let word = |id: ValueId| self.tree.var(id).filter(|var| words.contains_key(var));
        if self.tree.var(wide).is_some() {
            return word(wide).map(|var| vec![var]);
        }
        let users = self.printed_users(wide);
        let copies: Option<Vec<VarIx>> = users
            .iter()
            .map(|&user| match user {
                User::Value(reader) if matches!(self.function.value(reader).op, Op::Phi { .. }) => {
                    word(reader)
                }
                _ => None,
            })
            .collect();
        copies.filter(|copies| !copies.is_empty())
    }

    /// How `user` reads `id`, 32 bits that print as a variable or parameter.
    /// `words` has the variables that would be `uint32_t`.
    fn signed_read(&self, id: ValueId, user: User, words: &HashMap<VarIx, usize>) -> Read {
        let function = self.function;
        let reader = match user {
            User::Value(reader) => reader,
            // C converts to the return type by the same bits.
            User::Whole(_) if self.returned_only(id) => return Read::Bits,
            User::Whole(_) | User::Argument => return Read::Unknown,
        };
        let value = function.value(reader);
        match &value.op {
            Op::Phi { .. } => match self.tree.var(reader) {
                Some(var) if value.bits == 32 => Read::Copy(vec![var]),
                Some(_) => Read::Unknown,
                // A join the text gives no variable is never printed.
                None => Read::Bits,
            },
            Op::Cmp { a, b, .. } if a == b => Read::Unknown,
            Op::Cmp { pred, .. } => match pred {
                Pred::Slt | Pred::Sle | Pred::Sgt | Pred::Sge => Read::Signed,
                Pred::Eq | Pred::Ne => Read::Bits,
                _ => Read::Unsigned,
            },
            Op::Store { addr, v, .. } if *v == id && *addr != id => Read::Bits,
            Op::Extract { lo: 0, .. } => Read::Bits,
            Op::Extract { .. } => Read::Unsigned,
            Op::Ext { signed: true, .. } if value.bits == 64 => Read::Signed,
            Op::Ext { signed: false, .. } if value.bits == 64 => {
                if self.cut_beside_literal(reader) {
                    Read::Bits
                } else if let Some(copies) = self.copied_wide(reader, words) {
                    Read::Copy(copies)
                } else {
                    Read::Unsigned
                }
            }
            // The integer an XMM register is given to be converted.
            Op::Ext { signed: false, .. }
                if value.bits == 128 && self.tree.var(reader).is_none() =>
            {
                let users = self.printed_users(reader);
                let converted = !users.is_empty()
                    && users.iter().all(|&user| {
                        let User::Value(effect) = user else {
                            return false;
                        };
                        let results = self.printed_users(effect);
                        !results.is_empty()
                            && results.iter().all(|&result| {
                                matches!(result, User::Value(result)
                                if crate::decompile::calls::packed_conversion(function, result)
                                    .is_some_and(|(op, source, _)| {
                                        op == crate::ir::X86FloatOp::FromSigned
                                            && source == reader
                                    }))
                            })
                    });
                if converted {
                    Read::Signed
                } else {
                    Read::Unknown
                }
            }
            Op::Bin(op, a, b) if value.bits == 32 => match op {
                _ if *a == id && *b != id && self.literal_beside(*op, *b) => Read::Bits,
                BinaryOp::Add | BinaryOp::Subtract => Read::Unsigned,
                BinaryOp::ShiftArithmeticRight | BinaryOp::X86ShiftArithmeticRight
                    if *a == id
                        && *b != id
                        && self
                            .constant(*b)
                            .is_some_and(|count| (0..32).contains(&count)) =>
                {
                    Read::Signed
                }
                BinaryOp::Multiply | BinaryOp::And | BinaryOp::Or | BinaryOp::Xor => Read::Unsigned,
                BinaryOp::ShiftLeft
                | BinaryOp::ShiftRight
                | BinaryOp::X86ShiftLeft
                | BinaryOp::X86ShiftRight
                    if *a == id
                        && *b != id
                        && self
                            .constant(*b)
                            .is_some_and(|count| (0..32).contains(&count)) =>
                {
                    Read::Unsigned
                }
                _ => Read::Unknown,
            },
            Op::Not(_) | Op::Neg(_) => Read::Unsigned,
            // C gives a choice between an `int` and an `unsigned` the
            // second type, by the same bits; the variable takes them.
            Op::Select { c, .. }
                if *c != id && value.bits == 32 && self.tree.var(reader).is_some() =>
            {
                Read::Bits
            }
            Op::Intrinsic { .. } => match emit::x86_division(function, reader) {
                Some((signed, ..)) if value.bits == 32 => {
                    if signed {
                        Read::Signed
                    } else {
                        Read::Unsigned
                    }
                }
                _ => match emit_text::signed_conversion(function, reader) {
                    Some(32) => Read::Signed,
                    _ => Read::Unknown,
                },
            },
            _ => Read::Unknown,
        }
    }
}
