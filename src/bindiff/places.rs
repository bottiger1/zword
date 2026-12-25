//! What an address in the code may name.
//!
//! The end of an array is where the next object begins, and `tab[i - 1]`
//! reads from an address that lies in the object before `tab`: the object an
//! address lies in need not be the one the code computes it from. A linker
//! that folds equal functions gives one address several names. So a use has
//! [`Holders`]: every name it may be, each with the offset the address has
//! from it. Two uses that share a holder may be the same use of the source,
//! whatever the nearest name is, and where a holder is the only one the two
//! share, it is what both use.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use iced_x86::{
    FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register,
};

use super::{
    facts::Build,
    features::{INSIDE, Reference},
    shifts::{instructions, place_of},
    weak::whole,
};
use crate::function_index::NameKind;

/// Bytes an address may lie before an object or behind it and still be
/// computed from it, where a register is added to it: a few records.
const REACH: u64 = 256;
/// Instructions read for what becomes of an address.
const TAKEN_STEPS: usize = 96;

/// Names, each with how far behind its start the address is.
pub(super) type Holders = BTreeSet<(String, i64)>;

/// What the code does with an address it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Taken {
    /// It reads or writes there: the address is that of what lies there.
    Used,
    /// It keeps it or gives it to a function, with nothing added: it is in
    /// an object, or the end of one.
    Kept,
    /// Not known: it may be added to first.
    Unknown,
}

/// Whether the compiler or its start-up files make the object: no source has
/// its end, nor adds to its address.
fn is_made(name: &str) -> bool {
    ["_ZT", "_ZGV", "??_"]
        .iter()
        .any(|start| name.starts_with(start))
        || ["completed", "__dso_handle"].contains(&whole(name))
}

/// The names of a build, by what they are at.
#[derive(Debug, Default)]
pub(super) struct Names<'a> {
    /// Of data, by address.
    pub data: BTreeMap<u64, Vec<&'a str>>,
    /// Of functions, by ordinal.
    pub functions: HashMap<u32, Vec<&'a str>>,
}

impl<'a> Build<'a> {
    pub(super) fn names(&self) -> &Names<'a> {
        self.names.get_or_init(|| {
            let mut out = Names::default();
            for ordinal in 0..self.index.name_count() {
                let name = self.index.name(ordinal);
                if name.name.is_empty() || name.inferred_from.is_some() {
                    continue;
                }
                if name.kind == NameKind::Data {
                    out.data.entry(name.address).or_default().push(name.name);
                } else if name.kind == NameKind::Function
                    && let Some(function) = name.function
                    && self.index.function(function).address == name.address
                {
                    let names = out.functions.entry(function as u32).or_default();
                    names.push(name.name);
                }
            }
            out
        })
    }

    /// Every name of the function: more than one where one address has
    /// several.
    pub fn function_names(&self, ordinal: u32) -> BTreeSet<&'a str> {
        self.names()
            .functions
            .get(&ordinal)
            .into_iter()
            .flatten()
            .copied()
            .collect()
    }

    /// Where the object starts that `address` lies in.
    pub fn start_of(&self, address: u64) -> Option<u64> {
        if self.names().data.contains_key(&address) {
            return Some(address);
        }
        self.data.object_at(address).map(|object| object.start)
    }

    /// The names whose object has its end at `address`, and those whose
    /// object has no size and which nothing else is named behind.
    fn ends_at(&self, address: u64) -> Vec<u64> {
        let names = &self.names().data;
        let mut out: Vec<u64> = self
            .data
            .objects_near(address, 0)
            .filter(|object| object.end == address)
            .map(|object| object.start)
            .collect();
        if self.image.info.format == "pe"
            && let Some((start, _)) = names.range(..address).next_back()
            && names.contains_key(&address)
            && self
                .data
                .object_at(*start)
                .is_none_or(|object| object.start != *start)
        {
            out.push(*start);
        }
        out
    }

    /// The names of the objects that end where `address` is, apart from
    /// those a compiler makes.
    pub fn ends(&self, address: u64) -> Holders {
        let mut out = Holders::new();
        for start in self.ends_at(address) {
            self.hold(start, address, false, &mut out);
        }
        out
    }

    fn hold(&self, start: u64, address: u64, made: bool, out: &mut Holders) {
        let offset = address.wrapping_sub(start) as i64;
        for name in self.names().data.get(&start).into_iter().flatten() {
            if made || !is_made(name) {
                out.insert((whole(name).to_owned(), offset));
            }
        }
    }

    /// The names of the object `address` lies in.
    pub fn inside(&self, address: u64) -> Holders {
        let mut out = Holders::new();
        if let Some(start) = self.start_of(address) {
            self.hold(start, address, true, &mut out);
        }
        out
    }

    /// Every name the code may compute `address` from.
    pub fn holders(&self, address: u64, taken: Taken) -> Holders {
        let mut out = self.inside(address);
        if taken == Taken::Used {
            return out;
        }
        out.extend(self.ends(address));
        if taken == Taken::Kept {
            return out;
        }
        for object in self.data.objects_near(address, REACH) {
            self.hold(object.start, address, false, &mut out);
        }
        // An ELF name without a size is the linker's or of assembly.
        if self.image.info.format != "pe" {
            return out;
        }
        let near = address.saturating_sub(REACH)..=address.saturating_add(REACH);
        for (start, _) in self.names().data.range(near) {
            let sized = self
                .data
                .object_at(*start)
                .is_some_and(|object| object.start == *start);
            if !sized {
                self.hold(*start, address, false, &mut out);
            }
        }
        out
    }

    /// Whether the address that the function at `ordinal` takes lies inside an
    /// object and may be a number made of another one's: `names - 8`, for a
    /// list counted from one. Only what is read or written there says that it
    /// is not, or a constructor or destructor that stores its class's table
    /// ([`INSIDE`], see [`super::class_tables`]).
    pub fn is_unsure(&self, ordinal: u32, reference: &Reference) -> bool {
        reference.view != INSIDE
            && self
                .start_of(reference.target)
                .is_some_and(|start| start != reference.target)
            && self.taken(ordinal, reference) != Taken::Used
    }

    /// What the function at `ordinal` does with the address `reference`
    /// takes.
    pub fn taken(&self, ordinal: u32, reference: &Reference) -> Taken {
        // A slot is bound to a name, and a value is read where it lies.
        if reference.through || reference.width != 0 && !reference.indexed {
            return Taken::Used;
        }
        if reference.indexed {
            return Taken::Unknown;
        }
        let mut listing = self.listing.borrow_mut();
        if listing.0 != Some(ordinal) {
            let code = instructions(&self.image, self.features, ordinal, 64);
            *listing = (Some(ordinal), unpadded(code.unwrap_or_default()));
        }
        let code = &listing.1;
        let at = reference.instruction as usize;
        let holds = code.get(at).is_some_and(|one| {
            one.is_ip_rel_memory_operand() && one.ip_rel_memory_address() == reference.target
                || (0..one.op_count()).any(|operand| {
                    super::shifts::immediate_bits(one.op_kind(operand)).is_some()
                        && one.immediate(operand) == reference.target
                })
        });
        if !holds {
            return Taken::Unknown;
        }
        let object = self.start_of(reference.target);
        let inside = |offset: u64| {
            let address = reference.target.wrapping_add(offset);
            object.is_some() && self.start_of(address) == object
        };
        let arguments: &[Register] = if self.image.info.format == "pe" {
            &[Register::RCX, Register::RDX, Register::R8, Register::R9]
        } else {
            &[
                Register::RDI,
                Register::RSI,
                Register::RDX,
                Register::RCX,
                Register::R8,
                Register::R9,
            ]
        };
        followed(code, at, &inside, arguments)
    }
}

/// The instructions as [`Reference::instruction`] counts them.
pub(super) fn unpadded(code: Vec<Instruction>) -> Vec<Instruction> {
    let mut stopped = false;
    code.into_iter()
        .filter(|one| {
            let padding =
                one.mnemonic() == Mnemonic::Nop || stopped && one.code() == iced_x86::Code::Int3;
            if !padding {
                stopped = matches!(
                    one.flow_control(),
                    FlowControl::Return
                        | FlowControl::UnconditionalBranch
                        | FlowControl::IndirectBranch
                );
            }
            !padding
        })
        .collect()
}

/// What becomes of the address that the instruction at `at` takes.
pub(super) fn followed(
    code: &[Instruction],
    at: usize,
    inside: &dyn Fn(u64) -> bool,
    arguments: &[Register],
) -> Taken {
    let first = &code[at];
    if first.op0_kind() != OpKind::Register {
        // `mov [x], offset tab`: kept as it is.
        let kept = matches!(first.mnemonic(), Mnemonic::Mov | Mnemonic::Push);
        return if kept { Taken::Kept } else { Taken::Unknown };
    }
    if !matches!(first.mnemonic(), Mnemonic::Lea | Mnemonic::Mov) {
        return Taken::Unknown;
    }
    let held = first.op0_register().full_register();
    let mut info = InstructionInfoFactory::new();
    let (mut kept, mut other) = (false, false);
    let mut seen = BTreeSet::new();
    let mut ahead = vec![at + 1];
    while let Some(at) = ahead.pop() {
        let Some(one) = code.get(at) else {
            other = true;
            continue;
        };
        if !seen.insert(at) {
            continue;
        }
        if seen.len() > TAKEN_STEPS {
            return Taken::Unknown;
        }
        let memory = (0..one.op_count()).any(|operand| one.op_kind(operand) == OpKind::Memory);
        if memory && one.memory_base() == held && one.mnemonic() != Mnemonic::Lea {
            let offset = one.memory_displacement64();
            if one.memory_index() == Register::None && offset < 1 << 31 && inside(offset) {
                return Taken::Used;
            }
        }
        let (mut reads, mut writes) = (false, false);
        for used in info.info(one).used_registers() {
            if used.register().full_register() == held {
                let access = used.access();
                reads |= !matches!(access, OpAccess::Write | OpAccess::CondWrite);
                writes |= !matches!(access, OpAccess::Read | OpAccess::CondRead);
            }
        }
        if reads {
            // Stored as it is, and used for nothing else here.
            let stored = one.mnemonic() == Mnemonic::Push
                || one.mnemonic() == Mnemonic::Mov
                    && one.op0_kind() == OpKind::Memory
                    && one.op1_kind() == OpKind::Register
                    && one.op1_register() == held
                    && one.memory_base() != held
                    && one.memory_index() != held;
            kept |= stored;
            other |= !stored;
        }
        if writes {
            continue;
        }
        match one.flow_control() {
            FlowControl::Next => ahead.push(at + 1),
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                match place_of(code, one.near_branch_target()) {
                    Some(target) => ahead.push(target),
                    // A tail call takes it, or code that is not read here.
                    None if arguments.contains(&held) => kept = true,
                    None => other = true,
                }
                if one.flow_control() == FlowControl::ConditionalBranch {
                    ahead.push(at + 1);
                }
            }
            FlowControl::Call | FlowControl::IndirectCall => {
                if arguments.contains(&held) {
                    kept = true;
                } else if !matches!(held, Register::RAX | Register::R10 | Register::R11) {
                    ahead.push(at + 1);
                }
            }
            FlowControl::IndirectBranch if arguments.contains(&held) => kept = true,
            FlowControl::Return if held == Register::RAX => kept = true,
            FlowControl::Return => {}
            _ => other = true,
        }
    }
    if kept && !other {
        Taken::Kept
    } else {
        Taken::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What becomes of the address the first instruction takes, of an
    /// object with 16 bytes more.
    fn taken(bytes: &[u8]) -> Taken {
        let code = iced_x86::Decoder::with_ip(64, bytes, 0x1000, 0)
            .iter()
            .collect::<Vec<_>>();
        followed(&code, 0, &|offset| offset < 16, &[Register::RDI])
    }

    #[test]
    fn an_address_is_that_of_an_object_only_where_it_is_read() {
        let lea = [0x48, 0x8d, 0x3d, 0, 0x10, 0, 0]; // lea rdi,[rip+0x1000]
        let with = |rest: &[u8]| taken(&[&lea, rest].concat());
        // mov eax,[rdi+8]; ret
        assert_eq!(with(&[0x8b, 0x47, 0x08, 0xc3]), Taken::Used);
        // mov eax,[rdi-4], [rdi+0x20] and [rdi+rsi*4]: before it, behind it,
        // and wherever rsi says.
        assert_eq!(with(&[0x8b, 0x47, 0xfc, 0xc3]), Taken::Unknown);
        assert_eq!(with(&[0x8b, 0x47, 0x20, 0xc3]), Taken::Unknown);
        assert_eq!(with(&[0x8b, 0x04, 0xb7, 0xc3]), Taken::Unknown);
        // call; add rdi,rsi and call; mov [rsi],rdi and ret.
        assert_eq!(with(&[0xe8, 0, 0, 0, 0, 0xc3]), Taken::Kept);
        assert_eq!(
            with(&[0x48, 0x01, 0xf7, 0xe8, 0, 0, 0, 0, 0xc3]),
            Taken::Unknown
        );
        assert_eq!(with(&[0x48, 0x89, 0x3e, 0xc3]), Taken::Kept);
        // Indexed first and then given away.
        assert_eq!(
            with(&[0x8b, 0x04, 0xb7, 0xe8, 0, 0, 0, 0, 0xc3]),
            Taken::Unknown
        );
        // cmp rsi,rdi: the end of a loop.
        assert_eq!(with(&[0x48, 0x39, 0xfe, 0xc3]), Taken::Unknown);
    }
}
