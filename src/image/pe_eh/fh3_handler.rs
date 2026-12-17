//! Original-byte recognition of the statically linked x64 FH3 runtime.
//!
//! `__CxxFrameHandler3` reads an FH3 FuncInfo through the first
//! HandlerData DWORD; `__GSHandlerCheck_EH` checks the frame's cookie with
//! the record after that DWORD and then calls it with the dispatcher
//! context unchanged. As for FH4 ([`super::fh4_handler`]), a handler is
//! accepted when its code is one of the audited runtime builds byte for
//! byte, except the PC-relative operands that leave each body, and the
//! calls that carry the exception to `RtlUnwindEx` lead through more such
//! bodies. Two builds are known: MSVC 14.50's (`libvcruntime.lib`) and an
//! earlier one; they share the thread-data, failure and unwind bodies and
//! differ in the rest, so each is a chain of its own.

use crate::{image::Segment, pe_metadata::PeImportIndex};

use super::{
    ScopeEvidence,
    fh4_handler::{Body, GS_WRAPPER, THREAD_DATA, Template, matches_body, runtime_import},
    gs_check, rel32_target,
};

pub(super) struct Fh3HandlerProof {
    /// The cookie wrapper is in front: its record follows the FuncInfo
    /// DWORD.
    pub(super) gs_after_funcinfo: bool,
    pub(super) witnesses: Vec<ScopeEvidence>,
}

/// Where a checked operand of a body leads.
#[derive(Clone, Copy)]
enum Link {
    /// A call to the body of this node of the chain.
    Body(usize),
    /// A call to a `jmp rel32` (no unwind row of its own) to this node.
    Thunk(usize),
    /// A call through this kernel32 import's IAT slot.
    Import(&'static str),
}

struct Node {
    template: &'static Template,
    links: &'static [(usize, Link)],
}

/// One audited runtime build: its cookie wrapper, and the bodies from the
/// handler entry (node 0) to `RtlUnwindEx`.
struct Runtime {
    gs_wrapper: &'static Template,
    nodes: &'static [Node],
}

const THREAD: usize = 1;
const IMPL: usize = 2;
const FAILURE: usize = 3;
const DISPATCH: usize = 4;
const FIND: usize = 5;
const CATCH: usize = 6;
const ACTIVATION: usize = 7;
const UNWIND: usize = 8;

/// The entry reads the thread data three times and tail-calls the FH3
/// dispatcher through a jump; the dispatcher finds the handler, whose
/// catch path unwinds the nested frames through `RtlUnwindEx`.
const V14_50: Runtime = Runtime {
    gs_wrapper: &GS_WRAPPER,
    nodes: &[
        Node {
            template: &V14_50_FRONT,
            links: &[
                (0x26, Link::Body(THREAD)),
                (0x33, Link::Body(THREAD)),
                (0x3c, Link::Body(THREAD)),
                (0x6d, Link::Thunk(DISPATCH)),
            ],
        },
        Node {
            template: &THREAD_DATA,
            links: &[(0x5, Link::Body(IMPL)), (0x14, Link::Body(FAILURE))],
        },
        Node {
            template: &V14_50_THREAD_DATA_IMPL,
            links: &[
                (0x21, Link::Import("GetLastError")),
                (0xa9, Link::Import("SetLastError")),
            ],
        },
        Node {
            template: &THREAD_DATA_FAILURE,
            links: &[],
        },
        Node {
            template: &V14_50_DISPATCH,
            links: &[(0x2d, Link::Body(THREAD)), (0x1fe, Link::Body(FIND))],
        },
        Node {
            template: &V14_50_FIND_HANDLER,
            links: &[(0x445, Link::Body(CATCH)), (0x406, Link::Body(UNWIND))],
        },
        Node {
            template: &V14_50_CATCH,
            links: &[(0x214, Link::Body(ACTIVATION))],
        },
        Node {
            template: &V14_50_CATCH_ACTIVATION,
            links: &[(0xba, Link::Body(UNWIND))],
        },
        Node {
            template: &UNWIND_BRIDGE,
            links: &[(0xea, Link::Import("RtlUnwindEx"))],
        },
    ],
};

const EARLIER: Runtime = Runtime {
    gs_wrapper: &EARLIER_GS_WRAPPER,
    nodes: &[
        Node {
            template: &EARLIER_FRONT,
            links: &[
                (0x26, Link::Body(THREAD)),
                (0x33, Link::Body(THREAD)),
                (0x3c, Link::Body(THREAD)),
                (0x6d, Link::Thunk(DISPATCH)),
            ],
        },
        Node {
            template: &THREAD_DATA,
            links: &[(0x5, Link::Body(IMPL)), (0x14, Link::Body(FAILURE))],
        },
        Node {
            template: &EARLIER_THREAD_DATA_IMPL,
            links: &[
                (0x21, Link::Import("GetLastError")),
                (0xa8, Link::Import("SetLastError")),
            ],
        },
        Node {
            template: &THREAD_DATA_FAILURE,
            links: &[],
        },
        Node {
            template: &EARLIER_DISPATCH,
            links: &[(0x2e, Link::Body(THREAD)), (0x20d, Link::Body(FIND))],
        },
        Node {
            template: &EARLIER_FIND_HANDLER,
            links: &[(0x451, Link::Body(CATCH)), (0x412, Link::Body(UNWIND))],
        },
        Node {
            template: &EARLIER_CATCH,
            links: &[(0x227, Link::Body(ACTIVATION))],
        },
        Node {
            template: &EARLIER_CATCH_ACTIVATION,
            links: &[(0xb5, Link::Body(UNWIND))],
        },
        Node {
            template: &UNWIND_BRIDGE,
            links: &[(0xea, Link::Import("RtlUnwindEx"))],
        },
    ],
};

pub(super) fn prove<'data>(
    rva: u64,
    base: u64,
    read_code: impl Fn(u64, u64) -> Option<(u64, &'data [u8])>,
    owner_size: impl Fn(u64) -> Option<u64>,
    mapped_data: impl Fn(u64, u64) -> Option<(u64, &'data [u8])>,
    imports: Option<&PeImportIndex>,
    segments: &[Segment],
) -> Option<Fh3HandlerProof> {
    let imports = imports?;
    [&V14_50, &EARLIER].into_iter().find_map(|runtime| {
        prove_runtime(
            runtime,
            rva,
            base,
            &read_code,
            &owner_size,
            &mapped_data,
            imports,
            segments,
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn prove_runtime<'data>(
    runtime: &Runtime,
    rva: u64,
    base: u64,
    read_code: &impl Fn(u64, u64) -> Option<(u64, &'data [u8])>,
    owner_size: &impl Fn(u64) -> Option<u64>,
    mapped_data: &impl Fn(u64, u64) -> Option<(u64, &'data [u8])>,
    imports: &PeImportIndex,
    segments: &[Segment],
) -> Option<Fh3HandlerProof> {
    let checked = |entry, template: &Template| {
        if owner_size(entry)? != template.len {
            return None;
        }
        let (file_offset, bytes) = read_code(entry, template.len)?;
        matches_body(bytes, template).then_some(Body {
            rva: entry,
            file_offset,
            bytes,
        })
    };
    let mut witnesses = Vec::new();
    let wrapper = checked(rva, runtime.gs_wrapper);
    let entry = if let Some(wrapper) = wrapper {
        // As for FH4: only the cookie argument advances by one DWORD; the
        // original arguments are restored before the delegate is called.
        let gs_proof = gs_check::prove_helper(
            wrapper.relative(0x34)?,
            base,
            read_code,
            owner_size,
            mapped_data,
            Some(imports),
            segments,
        )?;
        let mut gs = gs_proof.into_iter().next()?;
        gs.bytes.truncate(12);
        witnesses.extend([
            wrapper.witness(base, 0x19, 0x1f)?,
            wrapper.witness(base, 0x4d, 0x17)?,
            gs,
        ]);
        wrapper.relative(0x60)?
    } else {
        rva
    };

    // Each node is matched once, at one address: every call the chain
    // checks to a node must reach that same body.
    let mut placed: Vec<Option<u64>> = vec![None; runtime.nodes.len()];
    let mut pending = vec![(0, entry)];
    while let Some((node, at)) = pending.pop() {
        match placed[node] {
            Some(known) if known == at => continue,
            Some(_) => return None,
            None => placed[node] = Some(at),
        }
        let spec = &runtime.nodes[node];
        let body = checked(at, spec.template)?;
        for &(operand, link) in spec.links {
            let target = body.relative(operand)?;
            match link {
                Link::Body(next) => {
                    witnesses.push(body.witness(base, operand.checked_sub(1)?, 5)?);
                    pending.push((next, target));
                }
                Link::Thunk(next) => {
                    witnesses.push(body.witness(base, operand.checked_sub(1)?, 5)?);
                    let (file_offset, bytes) = read_code(target, 5)?;
                    if bytes.first() != Some(&0xe9) || bytes.len() != 5 {
                        return None;
                    }
                    let thunk = Body {
                        rva: target,
                        file_offset,
                        bytes,
                    };
                    witnesses.push(thunk.witness(base, 0, 5)?);
                    pending.push((next, rel32_target(target, bytes, 1)?));
                }
                Link::Import(name) => {
                    witnesses.push(body.witness(base, operand.checked_sub(2)?, 6)?);
                    witnesses.push(runtime_import(base, target, name, imports, mapped_data)?);
                }
            }
        }
    }
    if placed.iter().any(Option::is_none) {
        return None;
    }
    Some(Fh3HandlerProof {
        gs_after_funcinfo: wrapper.is_some(),
        witnesses,
    })
}

// SHA-256 fingerprints of the complete audited instruction bodies, every
// PC-relative operand that leaves the body zeroed. The thread-data body is
// the one the FH4 chain matches.

const EARLIER_GS_WRAPPER: Template = Template {
    len: 127,
    references: &[0x34, 0x60],
    digest: [
        0xd0, 0xc7, 0x83, 0x5a, 0x53, 0x0a, 0xe6, 0x3f, 0x26, 0xf1, 0x4a, 0xd0, 0x9a, 0xe5, 0x87,
        0x7f, 0x09, 0xb4, 0xfb, 0x12, 0x0f, 0x5d, 0x63, 0xd2, 0xd6, 0xdf, 0x75, 0xaa, 0x99, 0x96,
        0xc8, 0x3b,
    ],
};
const EARLIER_FRONT: Template = Template {
    len: 134,
    references: &[0x26, 0x33, 0x3c, 0x6d],
    digest: [
        0x82, 0xed, 0x78, 0xa4, 0xc5, 0xf1, 0x15, 0x95, 0x4b, 0xbe, 0x3d, 0xdc, 0x6d, 0x62, 0x0e,
        0xd8, 0x58, 0x8b, 0x0b, 0x6d, 0x64, 0x05, 0x07, 0xe6, 0x4c, 0x8c, 0xc3, 0x00, 0x55, 0xf9,
        0xd6, 0x69,
    ],
};
const EARLIER_THREAD_DATA_IMPL: Template = Template {
    len: 191,
    references: &[
        0x11, 0x21, 0x27, 0x2e, 0x49, 0x4e, 0x5f, 0x65, 0x75, 0x91, 0x98, 0xa0, 0xa8,
    ],
    digest: [
        0x62, 0x43, 0xa8, 0x19, 0x82, 0x21, 0x4b, 0x1b, 0x5b, 0x67, 0xde, 0xdf, 0x35, 0xd3, 0xd0,
        0xcc, 0x94, 0xa8, 0xb9, 0x22, 0x6d, 0x42, 0x6a, 0xc0, 0xff, 0xd4, 0xca, 0x5a, 0x54, 0xa9,
        0xfc, 0x95,
    ],
};
const THREAD_DATA_FAILURE: Template = Template {
    len: 86,
    references: &[0x5, 0x14, 0x1a, 0x28, 0x47, 0x51],
    digest: [
        0x49, 0xc2, 0x6b, 0x62, 0x62, 0x45, 0x90, 0xc8, 0x59, 0xae, 0x90, 0x37, 0xbc, 0x6c, 0x0b,
        0x5d, 0x53, 0xdf, 0x3b, 0x9c, 0x35, 0xdc, 0xbe, 0x74, 0x87, 0x94, 0xb0, 0xf4, 0x27, 0xfb,
        0x65, 0x52,
    ],
};
const EARLIER_DISPATCH: Template = Template {
    len: 567,
    references: &[
        0x29, 0x2e, 0xb9, 0xdc, 0x111, 0x135, 0x184, 0x1d2, 0x20d, 0x232,
    ],
    digest: [
        0x74, 0x40, 0xca, 0x84, 0xe9, 0xbf, 0x78, 0xda, 0x5d, 0xe7, 0xc5, 0x56, 0xe7, 0x04, 0xcc,
        0x45, 0x19, 0x9d, 0x5b, 0x90, 0x22, 0xf6, 0x26, 0x34, 0x8e, 0x40, 0x68, 0xd0, 0x73, 0x6f,
        0xc5, 0x4d,
    ],
};
const EARLIER_FIND_HANDLER: Template = Template {
    len: 1230,
    references: &[
        0x1c, 0x5d, 0xa9, 0xb9, 0xc2, 0xd9, 0x104, 0x110, 0x119, 0x129, 0x135, 0x1a9, 0x25a, 0x273,
        0x28b, 0x2aa, 0x32c, 0x362, 0x384, 0x3a5, 0x3bc, 0x3d6, 0x412, 0x451, 0x456, 0x469, 0x487,
        0x490, 0x497, 0x4a0, 0x4a6, 0x4ac, 0x4b5, 0x4c3, 0x4c9,
    ],
    digest: [
        0x40, 0xe9, 0xc4, 0xa8, 0x9e, 0xde, 0x4b, 0x8d, 0xed, 0x5c, 0x55, 0x26, 0xe2, 0x76, 0xdb,
        0x07, 0x8d, 0xa7, 0xea, 0xdc, 0x64, 0xcf, 0xc5, 0xd9, 0x0a, 0xde, 0x73, 0x4f, 0x14, 0xef,
        0x0e, 0x7d,
    ],
};
const EARLIER_CATCH: Template = Template {
    len: 621,
    references: &[0x3a, 0x61, 0x69, 0xac, 0xee, 0x1ab, 0x1ba, 0x227, 0x268],
    digest: [
        0x3d, 0xaf, 0xde, 0x70, 0xc7, 0x00, 0x06, 0x76, 0x73, 0xb9, 0xd1, 0x33, 0x50, 0x30, 0xce,
        0xb2, 0x84, 0x20, 0x82, 0x21, 0x0b, 0x00, 0xe5, 0x74, 0x2c, 0x18, 0xda, 0x30, 0xe3, 0x34,
        0xca, 0x8c,
    ],
};
const EARLIER_CATCH_ACTIVATION: Template = Template {
    len: 209,
    references: &[0x39, 0x5f, 0x71, 0xb5],
    digest: [
        0x09, 0xb9, 0x3d, 0x1a, 0x1f, 0x17, 0x5f, 0x42, 0x64, 0x1e, 0x33, 0x35, 0xc2, 0x50, 0x7f,
        0x5a, 0xfa, 0x01, 0x9a, 0x7a, 0xc1, 0x78, 0xb7, 0x84, 0xe7, 0x75, 0x42, 0x94, 0xb8, 0xad,
        0x14, 0x8f,
    ],
};
const UNWIND_BRIDGE: Template = Template {
    len: 259,
    references: &[0x11, 0x23, 0x8c, 0xea, 0xf6],
    digest: [
        0xd2, 0x15, 0x17, 0xbd, 0x8d, 0x7b, 0x07, 0xc4, 0xb7, 0x64, 0x76, 0x85, 0xd8, 0xa3, 0x53,
        0x28, 0x63, 0x34, 0x8b, 0x98, 0x34, 0xd2, 0xfb, 0xd5, 0x85, 0x2c, 0x12, 0x28, 0xb6, 0xae,
        0x75, 0xff,
    ],
};
const V14_50_FRONT: Template = Template {
    len: 134,
    references: &[0x26, 0x33, 0x3c, 0x6d],
    digest: [
        0x7c, 0x9f, 0x71, 0xc5, 0x69, 0xce, 0xa7, 0x07, 0x08, 0xc9, 0xd0, 0xab, 0xd3, 0xa6, 0x07,
        0x53, 0xd6, 0x6b, 0xae, 0x83, 0x5f, 0xcf, 0xbf, 0xe7, 0x06, 0xbe, 0xc3, 0xcb, 0xa7, 0x99,
        0xae, 0xa1,
    ],
};
const V14_50_THREAD_DATA_IMPL: Template = Template {
    len: 192,
    references: &[
        0x11, 0x21, 0x27, 0x2f, 0x4a, 0x50, 0x61, 0x67, 0x78, 0x91, 0x99, 0xa1, 0xa9,
    ],
    digest: [
        0xf2, 0x92, 0xa3, 0x77, 0x34, 0xd3, 0xaa, 0x08, 0xc5, 0x08, 0x8d, 0xdc, 0x9c, 0x98, 0xa7,
        0xa5, 0x2f, 0x8c, 0x88, 0x9d, 0xd1, 0xa0, 0xa8, 0x12, 0x19, 0xe7, 0x32, 0x26, 0x20, 0x91,
        0x3d, 0x01,
    ],
};
const V14_50_DISPATCH: Template = Template {
    len: 551,
    references: &[
        0x28, 0x2d, 0xbd, 0xe0, 0x115, 0x138, 0x183, 0x1c3, 0x1fe, 0x222,
    ],
    digest: [
        0x8a, 0x04, 0x8b, 0x82, 0xa8, 0xc8, 0xcf, 0x12, 0x2b, 0xba, 0x8b, 0x89, 0x72, 0x6d, 0xd1,
        0x59, 0x1a, 0x63, 0xae, 0x06, 0x2b, 0x21, 0x8d, 0xa6, 0xf4, 0x07, 0x55, 0x13, 0xbe, 0xce,
        0xf7, 0xbd,
    ],
};
const V14_50_FIND_HANDLER: Template = Template {
    len: 1213,
    references: &[
        0x1c, 0x54, 0xa5, 0xb5, 0xbe, 0xcb, 0x104, 0x110, 0x119, 0x12c, 0x138, 0x1a9, 0x25d, 0x276,
        0x28e, 0x2a1, 0x32d, 0x361, 0x37b, 0x39a, 0x3aa, 0x3c4, 0x406, 0x445, 0x44a, 0x45d, 0x47b,
        0x484, 0x48b, 0x494, 0x49a, 0x4a0, 0x4a9, 0x4b2, 0x4b8,
    ],
    digest: [
        0xa0, 0x9b, 0x56, 0xa6, 0x87, 0xa6, 0x85, 0x30, 0x4a, 0xa6, 0xee, 0xb6, 0x5a, 0xd5, 0xbf,
        0xdc, 0x4a, 0x4d, 0x9e, 0xb0, 0x72, 0xdb, 0xfd, 0x9e, 0x08, 0x5a, 0x02, 0xf1, 0xf5, 0xa8,
        0x55, 0x89,
    ],
};
const V14_50_CATCH: Template = Template {
    len: 584,
    references: &[0x3a, 0x5e, 0x6a, 0xac, 0xee, 0x197, 0x1aa, 0x214, 0x243],
    digest: [
        0x1e, 0x39, 0xba, 0x32, 0x2e, 0x2d, 0x6d, 0x25, 0xbb, 0xc2, 0xf6, 0x1e, 0x7a, 0x65, 0x19,
        0xe0, 0x74, 0xa9, 0x1b, 0x0a, 0x93, 0x8f, 0x91, 0x36, 0x47, 0xab, 0x8d, 0xfb, 0xbc, 0xb5,
        0x51, 0x0e,
    ],
};
const V14_50_CATCH_ACTIVATION: Template = Template {
    len: 214,
    references: &[0x36, 0x5c, 0x72, 0xba],
    digest: [
        0xaa, 0x48, 0xfc, 0xb7, 0x1c, 0x7a, 0x97, 0xce, 0x8b, 0xdc, 0x9b, 0x0c, 0x6a, 0x62, 0x9d,
        0x6c, 0x96, 0x11, 0xaf, 0xb8, 0xa5, 0xc6, 0x0a, 0xbf, 0xf9, 0x00, 0x02, 0xaa, 0x8a, 0x10,
        0x7c, 0x2a,
    ],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chain_reaches_every_node_and_unwinds_through_its_import() {
        for runtime in [&V14_50, &EARLIER] {
            let mut reached = vec![false; runtime.nodes.len()];
            reached[0] = true;
            let mut unwinds = false;
            for node in runtime.nodes {
                for &(operand, link) in node.links {
                    // Each checked operand is one of the zeroed ones.
                    assert!(node.template.references.contains(&operand));
                    match link {
                        Link::Body(next) | Link::Thunk(next) => reached[next] = true,
                        Link::Import(name) => unwinds |= name == "RtlUnwindEx",
                    }
                }
            }
            assert!(reached.iter().all(|&r| r));
            assert!(unwinds);
        }
    }
}
