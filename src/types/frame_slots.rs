//! The frame slots of a PDB's local variables, as offsets from the stack
//! pointer at entry.
//!
//! A PDB places a local at an offset from the stack pointer or the frame
//! register of the function's body. How far below the entry those stand is
//! in the image: the unwind codes of the function's prologue (its pushes,
//! allocations and the frame register it sets). A function without them, or
//! whose codes do not add up to the frame the PDB says, keeps no slot.

use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

use super::model::{Frame, FrameLocal, FrameSlot, Ty};

/// The stack pointer and the frame register of a function's body, below the
/// stack pointer at entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Body {
    /// Bytes the prologue takes.
    taken: i64,
    /// The frame register's number, and its offset from the entry.
    frame: Option<(u8, i64)>,
}

/// The body of the function whose unwind information starts `info`
/// (version 1, not chained: a chained one describes a part of a function).
fn body(info: &[u8]) -> Option<Body> {
    const CHAINED: u8 = 4;
    let &[head, _, count, register, ..] = info else {
        return None;
    };
    if head & 7 != 1 || (head >> 3) & CHAINED != 0 {
        return None;
    }
    let codes = info.get(4..4 + usize::from(count) * 2)?;
    let code = |index: usize| {
        let at = codes.get(index * 2..index * 2 + 2)?;
        Some((at[1] & 15, at[1] >> 4, u16::from_le_bytes([at[0], at[1]])))
    };
    // Listed from the last instruction of the prologue to the first.
    let mut steps = Vec::new();
    let mut at = 0;
    while at < usize::from(count) {
        let (operation, info, _) = code(at)?;
        let word = |past: usize| code(at + past).map(|(_, _, word)| i64::from(word));
        at += match (operation, info) {
            // A push of a register.
            (0, _) => {
                steps.push(Some(8));
                1
            }
            (1, 0) => {
                steps.push(Some(word(1)? * 8));
                2
            }
            (1, 1) => {
                steps.push(Some(word(1)? | word(2)? << 16));
                3
            }
            (2, info) => {
                steps.push(Some(i64::from(info) * 8 + 8));
                1
            }
            // The frame register is set here.
            (3, _) => {
                steps.push(None);
                1
            }
            // Registers saved with moves.
            (4 | 8, _) => 2,
            (5 | 9, _) => 3,
            _ => return None,
        };
    }
    let mut taken = 0i64;
    let mut frame = None;
    for step in steps.into_iter().rev() {
        match step {
            Some(bytes) => taken += bytes,
            None => frame = Some((register & 15, i64::from(register >> 4) * 16 - taken)),
        }
    }
    Some(Body { taken, frame })
}

/// The functions of an image.
struct Functions<'data> {
    base: u64,
    /// The sections: address in the image and bytes.
    sections: Vec<(u64, &'data [u8])>,
    /// Body and length of the prologue, by entry.
    bodies: BTreeMap<u64, (Body, u64)>,
    /// The parts a chained unwind entry describes: entry of the function,
    /// first byte.
    parts: BTreeSet<(u64, u64)>,
}

impl<'data> Functions<'data> {
    /// Those of the x64 PE image `bytes`.
    fn of<R: object::ReadRef<'data>>(bytes: R) -> Option<Self> {
        use object::{LittleEndian as LE, pe, read::pe::ImageOptionalHeader};
        let file = object::read::pe::PeFile64::parse(bytes).ok()?;
        let table = file.section_table();
        let mut found = Functions {
            base: file.nt_headers().optional_header.image_base(),
            sections: table
                .iter()
                .filter_map(|section| {
                    let at = section.virtual_address.get(LE);
                    Some((u64::from(at), section.pe_data(bytes).ok()?))
                })
                .collect(),
            bodies: BTreeMap::new(),
            parts: BTreeSet::new(),
        };
        let directory = file.data_directory(pe::IMAGE_DIRECTORY_ENTRY_EXCEPTION)?;
        let entries = found
            .at(u64::from(directory.virtual_address.get(LE)))?
            .get(..directory.size.get(LE) as usize)?;
        let word = |bytes: &[u8], at: usize| {
            let bytes = bytes.get(at..at + 4)?;
            Some(u64::from(u32::from_le_bytes(bytes.try_into().ok()?)))
        };
        for entry in entries.as_chunks::<12>().0 {
            let (Some(from), Some(at)) = (word(entry, 0), word(entry, 8)) else {
                continue;
            };
            let Some(info) = found.at(at) else {
                continue;
            };
            if let Some(body) = body(info) {
                let prologue = u64::from(info[1]);
                found.bodies.insert(from, (body, prologue));
            } else if let &[head, _, count, _, ..] = info
                && head >> 3 & 4 != 0
                && let Some(parent) = word(info, 4 + usize::from(count).div_ceil(2) * 4)
            {
                found.parts.insert((parent, from));
            }
        }
        Some(found)
    }

    /// The bytes from `at` of the image to its section's end.
    fn at(&self, at: u64) -> Option<&'data [u8]> {
        self.sections
            .iter()
            .find_map(|&(start, bytes)| bytes.get(usize::try_from(at.checked_sub(start)?).ok()?..))
    }

    /// The places in the frame of the function `low..high` its instructions
    /// name: the instruction, the first byte from the entry stack pointer and
    /// one past the last. One that may stand for another place stands for
    /// each: a register the function once gives a frame address is taken for
    /// it everywhere.
    fn uses(&self, low: u64, high: u64, (body, prologue): &(Body, u64)) -> Option<Vec<Use>> {
        let length = usize::try_from(high.checked_sub(low)?).ok()?;
        let code = self.at(low)?.get(..length)?;
        let decoder = Decoder::with_ip(64, code, self.base + low, DecoderOptions::NONE);
        let after = self.base + low.checked_add(*prologue)?;
        // The stack pointer while the prologue moves it.
        let mut depth = 0i64;
        let mut stack = |instruction: &Instruction| {
            if instruction.ip() >= after {
                return -body.taken;
            }
            let before = depth;
            let to_stack = instruction.op0_kind() == OpKind::Register
                && instruction.op0_register() == Register::RSP;
            depth = match instruction.mnemonic() {
                Mnemonic::Push => depth - 8,
                Mnemonic::Sub if to_stack => match instruction.try_immediate(1) {
                    Ok(bytes) => depth.saturating_sub(bytes as i64),
                    // Its size is in a register: the last step.
                    Err(_) => -body.taken,
                },
                _ => depth,
            };
            before
        };
        // `mov` copies of the stack pointer, and `rbp` off one: a frame
        // register the unwind codes need not name. Any other `lea` makes the
        // address of a variable, and is itself the instruction that names it.
        let mut copies: Vec<(Register, i64)> = Vec::new();
        copies.extend(body.frame.and_then(|(number, at)| match number {
            5 => Some((Register::RBP, at)),
            13 => Some((Register::R13, at)),
            _ => None,
        }));
        let instructions: Vec<(Instruction, i64)> = (decoder.into_iter())
            .map(|instruction| (instruction, stack(&instruction)))
            .collect();
        for (instruction, depth) in &instructions {
            let depth = *depth;
            if instruction.op0_kind() != OpKind::Register {
                continue;
            }
            let to = instruction.op0_register();
            let copied: Vec<i64> = match instruction.mnemonic() {
                Mnemonic::Mov
                    if instruction.op1_kind() == OpKind::Register
                        && instruction.op1_register() == Register::RSP =>
                {
                    vec![depth]
                }
                Mnemonic::Lea
                    if to == Register::RBP && instruction.memory_index() == Register::None =>
                {
                    let add = instruction.memory_displacement64() as i64;
                    let base = instruction.memory_base();
                    let bases = (copies.iter())
                        .filter(|(copy, _)| *copy == base)
                        .map(|&(_, at)| at)
                        .chain((base == Register::RSP).then_some(depth));
                    bases.filter_map(|at| at.checked_add(add)).collect()
                }
                _ => continue,
            };
            for at in copied {
                if !copies.contains(&(to, at)) {
                    copies.push((to, at));
                }
            }
            if copies.len() > 16 {
                return None;
            }
        }
        let mut found = Vec::new();
        for (instruction, at) in instructions {
            if !(0..instruction.op_count())
                .any(|operand| instruction.op_kind(operand) == OpKind::Memory)
            {
                continue;
            }
            // An address, or an element: what it reaches is not said.
            let bytes = (instruction.memory_size().size() as i64).max(1);
            let base = instruction.memory_base();
            let bases = (copies.iter())
                .filter(|(copy, _)| *copy == base)
                .map(|&(_, at)| at)
                .chain((base == Register::RSP).then_some(at));
            for base in bases {
                let from = base.checked_add(instruction.memory_displacement64() as i64)?;
                found.push((instruction.ip(), from, from.checked_add(bytes)?));
            }
        }
        Some(found)
    }
}

/// An instruction and the bytes of the frame it names.
type Use = (u64, i64, i64);

/// A variable, one past its last byte in the frame (the last there is where
/// its size is not known), the code in which the bytes hold it, and whether
/// it can have the slot.
struct Placed {
    slot: FrameSlot,
    end: i64,
    live: Option<Vec<(u64, u64)>>,
    shown: bool,
}

impl Placed {
    /// Whether an instruction of `uses` that names one of its bytes lies in
    /// the code of `live`.
    fn used_in(&self, live: &[(u64, u64)], (ip, from, to): Use) -> Option<bool> {
        (from < self.end && self.slot.offset < to)
            .then(|| live.iter().any(|(from, to)| (from..to).contains(&&ip)))
    }

    /// Whether `other` is another variable in some of its bytes.
    fn overlaps(&self, other: &Self) -> bool {
        other.slot != self.slot && other.slot.offset < self.end && self.slot.offset < other.end
    }
}

/// Whether the bytes of `local` hold it wherever the function names them.
/// Another of the variables `locals` in one of the bytes, whatever is known
/// of it, holds them in its own code: no instruction there may name them.
/// Without the function's `uses` nothing tells the two apart.
fn holds(local: &Placed, locals: &[Placed], uses: Option<&[Use]>) -> bool {
    let named_only = |live: &[(u64, u64)], inside: bool| {
        uses.is_some_and(|uses| {
            uses.iter()
                .filter_map(|&found| local.used_in(live, found))
                .all(|own| own == inside)
        })
    };
    local
        .live
        .as_deref()
        .is_none_or(|live| named_only(live, true))
        && locals
            .iter()
            .filter(|other| local.overlaps(other))
            .all(|other| {
                other
                    .live
                    .as_deref()
                    .is_some_and(|live| named_only(live, false))
            })
}

/// The slots of the frame locals `frames` of a PDB, from the image's `bytes`:
/// those that hold the variable wherever the function names them ([`holds`]).
/// `size` is a type's.
pub(super) fn place<'data, R: object::ReadRef<'data>>(
    frames: BTreeMap<u64, Option<Frame>>,
    bytes: R,
    size: &dyn Fn(&Ty) -> Option<u64>,
) -> BTreeMap<u64, Vec<FrameSlot>> {
    let mut placed = BTreeMap::new();
    if frames
        .values()
        .flatten()
        .all(|frame| frame.locals.is_empty())
    {
        return placed;
    }
    let Some(functions) = Functions::of(bytes) else {
        return placed;
    };
    for (low, frame) in frames {
        let (Some(at), Some(frame)) = (low.checked_sub(functions.base), frame) else {
            continue;
        };
        let Some(function) = functions.bodies.get(&at) else {
            continue;
        };
        let end = frame.end.saturating_sub(functions.base);
        let apart = functions
            .parts
            .range((at, 0)..=(at, u64::MAX))
            .any(|&(_, part)| !(at..end).contains(&part));
        let mut locals: Vec<Placed> = Vec::new();
        let mut lost = frame.lost;
        for local in frame.locals {
            let Some(offset) = slot(&local, &function.0) else {
                lost = true;
                break;
            };
            let bytes = size(&local.ty).and_then(|size| i64::try_from(size).ok());
            let end = bytes.map_or(i64::MAX, |bytes| offset.saturating_add(bytes.max(1)));
            let shown = local.shown
                && bytes.is_some_and(|bytes| bytes > 0)
                && offset >= -function.0.taken
                && end <= 0;
            let slot = FrameSlot {
                name: local.name,
                ty: local.ty,
                offset,
            };
            // Optimised output says one variable twice, once with the code it
            // is there in and once without: the code holds. Two of one name
            // and type say the same of the bytes, each in its code.
            match locals.iter_mut().find(|known| known.slot == slot) {
                Some(known) => {
                    known.shown |= shown;
                    known.live = match (known.live.take(), local.live) {
                        (Some(mut live), Some(more)) => {
                            live.extend(more);
                            Some(live)
                        }
                        (one, other) => one.or(other),
                    };
                }
                None => locals.push(Placed {
                    slot,
                    end,
                    live: local.live,
                    shown,
                }),
            }
        }
        if lost || !locals.iter().any(|local| local.shown) {
            continue;
        }
        let shares = |local: &Placed| locals.iter().any(|other| local.overlaps(other));
        let uses = (!apart
            && locals
                .iter()
                .any(|local| local.shown && (local.live.is_some() || shares(local))))
        .then(|| functions.uses(at, end, function))
        .flatten();
        let alone: Vec<FrameSlot> = (locals.iter())
            .filter(|local| local.shown && holds(local, &locals, uses.as_deref()))
            .map(|local| local.slot.clone())
            .collect();
        if !alone.is_empty() {
            placed.insert(low, alone);
        }
    }
    placed
}

/// Where `local` starts, from the stack pointer at entry; `None` from a
/// register that is not known to stand at one place.
fn slot(local: &FrameLocal, body: &Body) -> Option<i64> {
    let base = match (local.base, body.frame) {
        ("rsp", _) => -body.taken,
        ("rbp", Some((5, frame))) | ("r13", Some((13, frame))) => frame,
        _ => return None,
    };
    base.checked_add(local.offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Locals in the same bytes. The code of the inner one lies in that of
    /// the outer one: an instruction there names either, so neither has the
    /// slot, though every instruction lies in the outer one's code. Where
    /// they are live one after the other, the one all instructions belong to
    /// has it.
    #[test]
    fn a_local_whose_bytes_another_holds_has_no_slot() {
        let local = |name: &str, offset, bytes, live: Option<(u64, u64)>| Placed {
            slot: FrameSlot {
                name: name.to_owned(),
                ty: Ty::Void,
                offset,
            },
            end: offset + bytes,
            shown: true,
            live: live.map(|live| vec![live]),
        };
        let shown = |locals: &[Placed], uses: Option<&[Use]>| -> Vec<String> {
            locals
                .iter()
                .filter(|local| holds(local, locals, uses))
                .map(|local| local.slot.name.clone())
                .collect()
        };
        let outer = || local("outer", -0x20, 8, Some((0x10, 0x40)));
        let inner = || local("inner", -0x1c, 4, Some((0x20, 0x30)));
        let whole = || local("whole", -0x20, 8, None);
        let later = || local("later", -0x20, 8, Some((0x50, 0x60)));
        let uses: &[Use] = &[(0x14, -0x20, -0x18), (0x24, -0x1c, -0x18)];
        assert_eq!(shown(&[outer()], Some(uses)), ["outer"]);
        assert!(shown(&[outer(), inner()], Some(uses)).is_empty());
        assert!(shown(&[whole(), inner()], Some(uses)).is_empty());
        assert!(shown(&[whole(), outer()], Some(uses)).is_empty());
        // No instruction names the bytes in the code of `later`.
        assert_eq!(shown(&[outer(), later()], Some(uses)), ["outer"]);
        // Other bytes, and instructions that could not be read.
        let beside = || local("beside", -0x18, 4, Some((0x10, 0x40)));
        assert_eq!(shown(&[outer(), beside()], Some(uses)), ["outer", "beside"]);
        assert!(shown(&[outer()], None).is_empty());
        assert_eq!(shown(&[whole()], None), ["whole"]);
    }

    /// What `UNWIND_INFO` says of `push rbp; push rdi; sub rsp, 0x148;
    /// lea rbp, [rsp + 0x20]`: the codes come last instruction first.
    #[test]
    fn a_prologue_places_the_stack_pointer_and_the_frame_register() {
        let info = [
            0x01, 0x0e, 5, 0x25, 0x0e, 0x03, 0x09, 0x01, 0x29, 0x00, 0x02, 0x70, 0x01, 0x50,
        ];
        let taken = 8 + 8 + 0x148;
        assert_eq!(
            body(&info),
            Some(Body {
                taken,
                frame: Some((5, 0x20 - taken)),
            })
        );
        // `sub rsp, 0x28` alone.
        assert_eq!(
            body(&[0x01, 4, 1, 0, 4, 0x42]),
            Some(Body {
                taken: 0x28,
                frame: None
            })
        );
        // Chained information, a version this does not read, and codes cut
        // short place nothing.
        assert_eq!(body(&[0x21, 4, 1, 0, 4, 0x42]), None);
        assert_eq!(body(&[0x02, 4, 1, 0, 4, 0x42]), None);
        assert_eq!(body(&[0x01, 4, 2, 0, 4, 0x01]), None);
    }
}
