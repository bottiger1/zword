//! The frame slots of a PDB's local variables, as offsets from the stack
//! pointer at entry.
//!
//! A PDB places a local at an offset from the stack pointer or the frame
//! register of the function's body. How far below the entry those stand is
//! in the image: the unwind codes of the function's prologue (its pushes,
//! allocations and the frame register it sets). A function without them, or
//! whose codes do not add up to the frame the PDB says, keeps no slot.

use std::collections::BTreeMap;

use super::model::{DebugInfo, FrameLocal, FrameSlot};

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

/// The bodies of the functions of the x64 PE image `bytes`, by entry.
fn bodies<'data, R: object::ReadRef<'data>>(bytes: R) -> BTreeMap<u64, Body> {
    use object::{LittleEndian as LE, pe, read::pe::ImageOptionalHeader};
    let read = || {
        let file = object::read::pe::PeFile64::parse(bytes).ok()?;
        let base = file.nt_headers().optional_header.image_base();
        let sections = file.section_table();
        let directory = file.data_directory(pe::IMAGE_DIRECTORY_ENTRY_EXCEPTION)?;
        let table = sections.pe_data_at(bytes, directory.virtual_address.get(LE))?;
        let table = table.get(..directory.size.get(LE) as usize)?;
        let mut found = BTreeMap::new();
        for entry in table.chunks_exact(12) {
            let word = |at: usize| {
                u32::from_le_bytes([entry[at], entry[at + 1], entry[at + 2], entry[at + 3]])
            };
            if let Some(body) = sections.pe_data_at(bytes, word(8)).and_then(body) {
                found.insert(base + u64::from(word(0)), body);
            }
        }
        Some(found)
    };
    read().unwrap_or_default()
}

/// Gives `info` the slots of its functions' frame locals, from the image's
/// `bytes`.
pub(super) fn place<'data, R: object::ReadRef<'data>>(info: &mut DebugInfo, bytes: R) {
    let frames = std::mem::take(&mut info.frames);
    if frames.is_empty() {
        return;
    }
    let bodies = bodies(bytes);
    for (low, frame) in frames {
        let (Some(body), Some(frame)) = (bodies.get(&low), frame) else {
            continue;
        };
        let slots: Vec<FrameSlot> = frame
            .locals
            .into_iter()
            .filter_map(|local| slot(local, body))
            .collect();
        if !slots.is_empty() {
            info.frame_slots.insert(low, slots);
        }
    }
}

/// Where `local` stands: wholly in the frame, below the return address.
fn slot(local: FrameLocal, body: &Body) -> Option<FrameSlot> {
    let base = match (local.base, body.frame) {
        ("rsp", _) => -body.taken,
        ("rbp", Some((5, frame))) | ("r13", Some((13, frame))) => frame,
        _ => return None,
    };
    let offset = base.checked_add(local.offset)?;
    (offset >= -body.taken && offset < 0).then_some(FrameSlot {
        name: local.name,
        ty: local.ty,
        offset,
        live: local.live,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
