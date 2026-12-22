//! Function sources and transfer attributions of PE x86-64 code, against a
//! hand-assembled image and MSVC builds.
//!
//! Every expected address below is computed from the instruction encodings
//! written in this file (Intel SDM) and the table layout of
//! `common::corpus::pe`, or read from the linker map of an MSVC build
//! (`tests/fixtures/eh_funclets`), never from discovery's own output.

mod common;

use anyhow::Result;
use common::{Scratch, corpus};
use serde_json::json;
use zword::analysis::{Limits, analyze_function};
use zword::discovery::{self, CandidateEvidence, DiscoveryLimits};
use zword::function_index::NameQuery;
use zword::image::Image;
use zword::onecall::{self, Detail, Session, Subject, Tool};
use zword::pe_metadata::PeImportTable;

const BASE: u64 = 0x1_4000_0000;
/// `.rdata` is at file offset 0x600 and RVA 0x2000.
const RDATA_FILE: usize = 0x600;
/// The import address table row of `ExitProcess` (`.rdata+0xd8`).
const IAT_SLOT: u64 = BASE + 0x20d8;
/// The delay-load address table row (`.rdata+0x270`) and its descriptor.
const DELAY_SLOT: u64 = BASE + 0x2270;
const DELAY_DESCRIPTOR: u64 = BASE + 0x2200;
/// The slot `GuardCFDispatchFunctionPointer` names in this image.
const GUARD_SLOT: u64 = BASE + 0x2380;

fn rel32(from_next: u64, to: u64) -> [u8; 4] {
    (to.wrapping_sub(from_next) as u32).to_le_bytes()
}

fn put(code: &mut [u8], offset: usize, bytes: &[u8]) {
    code[offset..offset + bytes.len()].copy_from_slice(bytes);
}

/// `.text` at RVA 0x1000. The exception directory row of the builder
/// covers 0x1000..0x100b.
fn code() -> Vec<u8> {
    let mut code = vec![0xcc_u8; 0x200];
    let at = |offset: u64| BASE + 0x1000 + offset;
    // 0x1000: xor eax,eax; jmp 0x1040 (a tail jump out of the row's range).
    put(&mut code, 0x00, &[0x31, 0xc0, 0xe9]);
    put(&mut code, 0x03, &rel32(at(0x07), at(0x40)));
    // 0x100c: ret (the builder's second export).
    code[0x0c] = 0xc3;
    // 0x1040: mov eax,42; ret.
    put(&mut code, 0x40, &[0xb8, 0x2a, 0, 0, 0, 0xc3]);
    // 0x104a after that RET and four INT3: xchg ax,ax aligning two jump
    // table rows (RVAs 0x220de) to 0x104c, as MSVC lays out a table in code.
    // Two bytes before a 4-byte boundary, it is not a hot-patch entry.
    put(
        &mut code,
        0x4a,
        &[0x66, 0x90, 0xde, 0x20, 0x02, 0x00, 0xde, 0x20, 0x02, 0x00],
    );
    // 0x1062 after padding: jmp qword ptr [rip+disp32] through the IAT row.
    put(&mut code, 0x62, &[0xff, 0x25]);
    put(&mut code, 0x64, &rel32(at(0x68), IAT_SLOT));
    // 0x1083 after padding, unaligned: lea rcx,[rdx+10h]; jmp 0x1040 (an
    // unwind funclet).
    put(&mut code, 0x83, &[0x48, 0x8d, 0x8a, 0x10, 0, 0, 0, 0xe9]);
    put(&mut code, 0x8b, &rel32(at(0x8f), at(0x40)));
    // 0x10a4 after padding: xchg ax,ax; mov eax,1; ret (a hot-patchable leaf).
    put(&mut code, 0xa4, &[0x66, 0x90, 0xb8, 1, 0, 0, 0, 0xc3]);
    // 0x10b4 after padding: xchg ax,ax; ret is alignment filler.
    put(&mut code, 0xb4, &[0x66, 0x90, 0xc3]);
    // 0x10c4 after padding: xchg ax,ax; nop; ret is alignment, not an entry.
    put(&mut code, 0xc4, &[0x66, 0x90, 0x90, 0xc3]);
    // 0x10e0: the delay-load thunk: lea rax,[DELAY_SLOT]; jmp 0x1100.
    put(&mut code, 0xe0, &[0x48, 0x8d, 0x05]);
    put(&mut code, 0xe3, &rel32(at(0xe7), DELAY_SLOT));
    code[0xe7] = 0xe9;
    put(&mut code, 0xe8, &rel32(at(0xec), at(0x100)));
    // 0x1100: the tail merge.
    put(&mut code, 0x100, &[0x48, 0x89, 0x4c, 0x24, 0x08]); // mov [rsp+8],rcx
    put(&mut code, 0x105, &[0x48, 0x8b, 0xd0]); // mov rdx,rax
    put(&mut code, 0x108, &[0x48, 0x8d, 0x0d]); // lea rcx,[descriptor]
    put(&mut code, 0x10b, &rel32(at(0x10f), DELAY_DESCRIPTOR));
    code[0x10f] = 0xe8; // call 0x1140
    put(&mut code, 0x110, &rel32(at(0x114), at(0x140)));
    put(&mut code, 0x114, &[0x48, 0x8b, 0x4c, 0x24, 0x08]); // mov rcx,[rsp+8]
    put(&mut code, 0x119, &[0xff, 0xe0]); // jmp rax
    // 0x1140: the helper: mov rax,[rdx]; ret.
    put(&mut code, 0x140, &[0x48, 0x8b, 0x02, 0xc3]);
    // 0x1160: mov rax,[rcx]; jmp qword ptr [GUARD_SLOT].
    put(&mut code, 0x160, &[0x48, 0x8b, 0x01, 0xff, 0x25]);
    put(&mut code, 0x165, &rel32(at(0x169), GUARD_SLOT));
    code
}

fn image(scratch: &Scratch) -> Result<Image> {
    let mut layout = corpus::pe(true, 0x8664, &code());
    // A load configuration at .rdata+0x300 (RVA 0x2300) whose size covers
    // GuardCFDispatchFunctionPointer at offset 120.
    let config = RDATA_FILE + 0x300;
    corpus::le32(&mut layout.bytes, config, 0x100);
    corpus::le64(&mut layout.bytes, config + 120, GUARD_SLOT);
    corpus::le32(&mut layout.bytes, layout.directories + 10 * 8, 0x2300);
    corpus::le32(&mut layout.bytes, layout.directories + 10 * 8 + 4, 0x100);
    let path = scratch.file("sources.dll", &layout.bytes);
    Ok(Image::open(&path)?)
}

#[test]
fn pe_tail_jumps_thunks_funclets_and_hotpatch_leaves_are_function_sources() -> Result<()> {
    let scratch = Scratch::new("discovery-sources");
    let found = discovery::discover(&image(&scratch)?, DiscoveryLimits::default());
    let evidence = |address: u64| {
        found
            .candidates
            .iter()
            .find(|candidate| candidate.address == address)
            .map(|candidate| candidate.evidence.clone())
    };
    assert_eq!(
        evidence(BASE + 0x1040),
        Some(vec![CandidateEvidence::TailJump {
            source: BASE + 0x1002
        }])
    );
    assert_eq!(
        evidence(BASE + 0x1062),
        Some(vec![CandidateEvidence::PeImportThunk { slot: IAT_SLOT }])
    );
    assert_eq!(
        evidence(BASE + 0x1083),
        Some(vec![CandidateEvidence::PaddingAlignedStart])
    );
    assert_eq!(
        evidence(BASE + 0x10a4),
        Some(vec![CandidateEvidence::PaddingAlignedStart])
    );
    for address in [BASE + 0x10b4, BASE + 0x10b5, BASE + 0x10b6] {
        assert_eq!(
            evidence(address),
            None,
            "return-only filler at {address:#x}"
        );
    }
    assert_eq!(
        evidence(BASE + 0x10c4),
        None,
        "alignment NOPs open no entry"
    );
    for address in [BASE + 0x10c5, BASE + 0x10c6] {
        assert_eq!(evidence(address), None);
    }
    // 0x1040 is decoded from the entry before the gap scan, so the padding
    // after its RET follows the end of a function; the two-byte NOP there
    // aligns table rows and opens no entry.
    for address in [BASE + 0x104a, BASE + 0x104b, BASE + 0x104c] {
        assert_eq!(evidence(address), None, "{address:#x}");
    }
    Ok(())
}

#[test]
fn pe_delay_load_and_guard_dispatch_jumps_are_attributed_to_their_slots() -> Result<()> {
    let scratch = Scratch::new("discovery-transfers");
    let image = image(&scratch)?;
    let limits = Limits {
        max_instructions: 256,
        max_blocks: 64,
    };
    let transfer = |entry: u64, jump: u64| -> Result<_> {
        let graph = analyze_function(&image, entry, limits)?;
        Ok(graph
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .find(|record| record.address == jump)
            .and_then(|record| record.pe_import.clone()))
    };
    let delay = transfer(BASE + 0x10e0, BASE + 0x1119)?.expect("the jmp rax is attributed");
    assert_eq!(delay.use_site.slot_address, DELAY_SLOT);
    assert_eq!(delay.use_site.load_address, BASE + 0x10e0);
    assert_eq!(delay.use_site.setup_address, Some(BASE + 0x110f));
    assert_eq!(delay.target.table, PeImportTable::DelayLoad);
    assert_eq!(
        delay.target.name.as_ref().map(|name| name.text.as_str()),
        Some("ExitProcess")
    );
    // The tail merge alone does not know which row RAX holds.
    assert!(transfer(BASE + 0x1100, BASE + 0x1119)?.is_none());

    let guard = transfer(BASE + 0x1160, BASE + 0x1163)?.expect("the guard jump is attributed");
    assert_eq!(guard.target.slot_address, GUARD_SLOT);
    assert_eq!(
        guard.target.name.as_ref().map(|name| name.text.as_str()),
        Some("_guard_dispatch_icall")
    );
    // The name's offset is the load configuration field's: 0x900 + 120.
    assert_eq!(
        guard.target.name.as_ref().map(|name| name.file_offset),
        Some((RDATA_FILE + 0x300 + 120) as u64)
    );
    Ok(())
}

#[test]
fn one_call_delay_load_marks_the_observed_slot_even_with_duplicate_import_names() -> Result<()> {
    // Both tables have "kernel32.dll!ExitProcess". The exported entry jumps
    // through the delay slot, while the second function jumps through the
    // ordinary slot. Names alone cannot distinguish them.
    let mut code = [0xcc; 0x200];
    let entry = BASE + 0x1000;
    let ordinary = BASE + 0x100c;
    put(&mut code, 0x00, &[0xff, 0x25]);
    put(&mut code, 0x02, &rel32(entry + 6, DELAY_SLOT));
    put(&mut code, 0x0c, &[0xff, 0x25]);
    put(&mut code, 0x0e, &rel32(ordinary + 6, IAT_SLOT));

    let fixture = corpus::pe(true, 0x8664, &code);
    let scratch = Scratch::new("one-call-delay-load");
    let path = scratch.file("delay.dll", &fixture.bytes);
    let session = |bad_layout: bool| {
        let mut bytes = fixture.bytes.clone();
        if bad_layout {
            // An out-of-image delay directory is incomplete. Preserve the
            // jump bytes to prove that instruction evidence is insufficient.
            corpus::le32(&mut bytes, fixture.directories + 13 * 8, 0x4000);
        }
        let input = if bad_layout {
            scratch.file("unreadable-delay.dll", &bytes)
        } else {
            path.clone()
        };
        zword::store::snapshot_input(&input, &scratch.0, bytes.len() as u64)
    };
    let snapshot = session(false)?;
    let open = || {
        let image = zword::lookup::open_image(&snapshot.path, |path| {
            zword::native_view::ImageSource::resolve_in_store(&scratch.0, path)
        })?;
        Ok((snapshot.path.clone(), image))
    };
    let one = Session::new(&scratch.0, &snapshot.binary_id, &open);
    let query = |text: &str| NameQuery {
        text: text.to_owned(),
        ..Default::default()
    };
    let find = onecall::find_function(&one, &query("ExitProcess"), 0, 16)?;
    let rows = find["matches"].as_array().expect("import rows");
    let row_at = |address| {
        let address = onecall::hex(address);
        rows.iter()
            .find(|row| row["address"] == address && row["kind"] == "import")
            .expect("one slot per table")
    };
    let delayed = row_at(DELAY_SLOT);
    let normal = row_at(IAT_SLOT);
    assert_eq!(delayed["library"], normal["library"]);
    assert_eq!(delayed["name"], normal["name"]);
    assert_eq!(delayed["delay_load"], true);
    assert_eq!(
        delayed["delay_load_evidence"]["descriptor_file_offset"],
        0x800
    );
    assert_eq!(delayed["delay_load_evidence"]["iat_file_offset"], 0x870);
    assert!(normal.get("delay_load").is_none(), "{normal}");

    let result = onecall::find_function(&one, &query("entry"), 0, 8)?;
    let exported = &result["matches"][0];
    let jump = "jumps_through_delay_load_slot";
    assert_eq!(exported["named_by"][0], "pe_export");
    assert_eq!(exported[jump]["slot"], onecall::hex(DELAY_SLOT));
    assert_eq!(exported[jump]["import"], "ExitProcess");
    assert_eq!(
        exported["delay_load_evidence"]["jump"],
        json!({"address": onecall::hex(entry), "file_offset": 0x400, "bytes": "ff256a120000"}),
    );

    let brief = |tool, answer| onecall::shaped(tool, Detail::Brief, answer, false);
    let result = brief(Tool::FindFunction, result);
    assert_eq!(result["matches"][0][jump]["slot"], onecall::hex(DELAY_SLOT));
    let interior = brief(Tool::FunctionAt, onecall::function_at(&one, entry + 1)?);
    assert_eq!(interior["match"], "body", "{interior}");
    assert_eq!(interior["function"][jump]["slot"], onecall::hex(DELAY_SLOT));
    let incoming = brief(Tool::FunctionAt, onecall::function_at(&one, ordinary)?);
    assert!(incoming["function"].get(jump).is_none(), "{incoming}");

    let graph = |address| {
        onecall::call_graph(&one, &Subject::Address(address), true, 0, 16)
            .map(|answer| brief(Tool::Callees, answer))
    };
    let delayed = graph(entry)?;
    assert_eq!(delayed["total"], 1, "{delayed}");
    assert_eq!(
        delayed["subject"]["function"][jump]["slot"],
        onecall::hex(DELAY_SLOT)
    );
    let edge = &delayed["callees"][0];
    assert_eq!(edge["delay_load"], true, "{delayed}");
    assert_eq!(edge["slot_address"], onecall::hex(DELAY_SLOT));
    assert_eq!(edge["via"], "jump_through_slot");
    assert_eq!(edge["call_sites"], json!([onecall::hex(entry)]));

    let ordinary = graph(ordinary)?;
    assert_eq!(ordinary["total"], 1, "{ordinary}");
    assert_eq!(
        ordinary["callees"][0]["slot_address"],
        onecall::hex(IAT_SLOT)
    );
    assert!(
        ordinary["callees"][0].get("delay_load").is_none(),
        "{ordinary}"
    );

    let incomplete = session(true)?;
    let open = || {
        let image = zword::lookup::open_image(&incomplete.path, |path| {
            zword::native_view::ImageSource::resolve_in_store(&scratch.0, path)
        })?;
        Ok((incomplete.path.clone(), image))
    };
    let one = Session::new(&scratch.0, &incomplete.binary_id, &open);
    let incomplete = brief(
        Tool::FindFunction,
        onecall::find_function(&one, &query("entry"), 0, 8)?,
    );
    assert!(incomplete["matches"][0].get(jump).is_none(), "{incomplete}");
    assert_eq!(
        incomplete["matches"][0]["delay_load_status"], "unverified",
        "{incomplete}"
    );
    Ok(())
}

/// The funclets the linker map of an MSVC build lists as functions
/// (`fn$dtor$N`, `fn$catch$N`), by address. Labels inside a funclet
/// (`__catch$fn$N`) and the funclets' unwind data (`$unwind$fn$catch$N`)
/// are not entries.
fn map_funclets(map: &str) -> Vec<(String, u64)> {
    let mut funclets: Vec<(String, u64)> = map
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let [_, name, address, "f", ..] = fields[..] else {
                return None;
            };
            (!name.starts_with(['_', '$']) && (name.contains("$dtor$") || name.contains("$catch$")))
                .then(|| Some((name.to_owned(), u64::from_str_radix(address, 16).ok()?)))
                .flatten()
        })
        .collect();
    funclets.sort_by_key(|(_, address)| *address);
    funclets
}

#[test]
fn msvc_cleanup_and_catch_funclets_the_exception_tables_name_are_function_sources() -> Result<()> {
    // `tests/fixtures/eh_funclets`: cleanup funclets that allocate no stack
    // have no exception-directory row, so only the FH3 unwind map of the
    // functions they clean up for names them (the padding before these
    // also shows that something starts there). FH4 names the destructor
    // itself instead, and only the catch funclets.
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/eh_funclets");
    for tables in ["fh3", "fh4"] {
        let map = std::fs::read_to_string(format!("{dir}/funclets_{tables}.map"))?;
        let mut funclets = map_funclets(&map);
        assert!(
            funclets.iter().any(|(name, _)| name.contains("$dtor$"))
                && funclets.iter().any(|(name, _)| name.contains("$catch$")),
            "{tables}: {funclets:?}"
        );
        if tables == "fh4" {
            funclets.retain(|(name, _)| name.contains("$catch$"));
        }
        let image = Image::open(std::path::Path::new(&format!(
            "{dir}/funclets_{tables}.dll"
        )))?;
        let found = discovery::discover(&image, DiscoveryLimits::default());
        for (name, address) in &funclets {
            let candidate = found
                .candidates
                .iter()
                .find(|candidate| candidate.address == *address);
            assert!(
                candidate.is_some_and(|candidate| candidate.evidence.iter().any(
                    |evidence| matches!(evidence, CandidateEvidence::PeExceptionHandler { .. })
                )),
                "{tables}: {name} at {address:#x}: {candidate:?}"
            );
        }
    }
    Ok(())
}

/// The address of the symbol whose decorated name starts with `prefix` in
/// the linker map.
fn map_function(map: &str, prefix: &str) -> u64 {
    map.lines()
        .find_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let [_, name, address, ..] = fields[..] else {
                return None;
            };
            name.starts_with(prefix)
                .then(|| u64::from_str_radix(address, 16).ok())?
        })
        .unwrap_or_else(|| panic!("no {prefix} in the map"))
}

fn eh_fixture(name: &str) -> Result<(String, Vec<u64>, Image)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/eh_funclets");
    let map = std::fs::read_to_string(format!("{dir}/{name}.map"))?;
    let extension = if name.starts_with("cold") {
        "exe"
    } else {
        "dll"
    };
    let image = Image::open(std::path::Path::new(&format!("{dir}/{name}.{extension}")))?;
    let starts = discovery::discover(&image, DiscoveryLimits::default())
        .candidates
        .iter()
        .map(|candidate| candidate.address)
        .collect();
    Ok((map, starts, image))
}

#[test]
fn msvc_cleanup_funclets_without_padding_are_functions() -> Result<()> {
    // At /O1 nothing separates the funclets, so no padding shows a start.
    let (map, starts, image) = eh_fixture("funclets_o1")?;
    let funclets = map_funclets(&map);
    assert!(
        funclets.iter().any(|(name, address)| {
            name.contains("$dtor$")
                && image
                    .read_code(address - 1, 1)
                    .is_ok_and(|byte| byte != [0xcc])
        }),
        "{funclets:x?}"
    );
    for (name, address) in funclets {
        assert!(starts.contains(&address), "{name} at {address:#x}");
    }
    Ok(())
}

#[test]
fn a_leaf_only_a_cleanup_funclet_jumps_to_is_a_function() -> Result<()> {
    for (name, before) in [("leaf_pad1_0", [0xc3, 0xcc]), ("leaf_pad0_0", [0x5b, 0xc3])] {
        let (map, starts, image) = eh_fixture(name)?;
        let leaf = map_function(&map, "??1Leaf@@");
        assert_eq!(image.read_code(leaf - 2, 2)?, before, "{name}");
        assert!(starts.contains(&leaf), "{name}: {leaf:#x} in {starts:x?}");
        for (funclet, address) in map_funclets(&map) {
            assert!(starts.contains(&address), "{name}: {funclet}");
        }
    }
    Ok(())
}

#[test]
fn the_register_jump_that_ends_a_delay_load_tail_merge_starts_no_function() -> Result<()> {
    let (map, starts, image) = eh_fixture("delay")?;
    let merge = map_function(&map, "__tailMerge_");
    // `jmp +0` ends the declared range; `jmp rax` follows it.
    let code = image.read_code(merge, 0x100)?;
    let jump = code
        .windows(4)
        .position(|bytes| bytes == [0xeb, 0x00, 0xff, 0xe0])
        .expect("the tail merge ends in jmp +0; jmp rax");
    assert!(starts.contains(&merge), "{starts:x?}");
    let register_jump = merge + jump as u64 + 2;
    assert!(!starts.contains(&register_jump), "{register_jump:#x}");
    Ok(())
}

#[test]
fn jumps_between_the_parts_of_a_split_leaf_start_no_function() -> Result<()> {
    // MSVC's profile-guided builds split leaves without unwind data too.
    let mut code = vec![0xcc_u8; 0x200];
    let at = |offset: u64| BASE + 0x1000 + offset;
    // 0x1000: xor eax,eax; jmp 0x1040, a tail call out of the row's range.
    put(&mut code, 0x00, &[0x31, 0xc0, 0xe9]);
    put(&mut code, 0x03, &rel32(at(0x07), at(0x40)));
    code[0x0c] = 0xc3;
    // 0x1040: cmp ecx,5; jne 0x1080; jp 0x1057; 0x104b: mov eax,1; ret.
    put(&mut code, 0x40, &[0x83, 0xf9, 0x05, 0x0f, 0x85]);
    put(&mut code, 0x45, &rel32(at(0x49), at(0x80)));
    put(&mut code, 0x49, &[0x7a, 0x0c, 0xb8, 1, 0, 0, 0, 0xc3]);
    // 0x1051, still in that function: mov eax,2; ret.
    put(&mut code, 0x51, &[0xb8, 2, 0, 0, 0, 0xc3]);
    // 0x1057, still in it: dec ecx; jmp 0x1087.
    put(&mut code, 0x57, &[0xff, 0xc9, 0xe9]);
    put(&mut code, 0x5a, &rel32(at(0x5e), at(0x87)));
    // 0x1080, a cold part: inc ecx; jmp 0x1051.
    put(&mut code, 0x80, &[0xff, 0xc1, 0xe9]);
    put(&mut code, 0x83, &rel32(at(0x87), at(0x51)));
    // 0x1087, another right behind it: mov edx,3; jmp 0x104b.
    put(&mut code, 0x87, &[0xba, 3, 0, 0, 0, 0xe9]);
    put(&mut code, 0x8d, &rel32(at(0x91), at(0x4b)));
    let scratch = Scratch::new("discovery-cold-leaf");
    let layout = corpus::pe(true, 0x8664, &code);
    let image = Image::open(&scratch.file("cold.dll", &layout.bytes))?;
    let found = discovery::discover(&image, DiscoveryLimits::default());
    let starts: Vec<u64> = found.candidates.iter().map(|c| c.address).collect();
    assert!(starts.contains(&at(0x40)), "{starts:x?}");
    for inside in [0x4b, 0x51, 0x57, 0x87] {
        assert!(!starts.contains(&at(inside)), "{inside:#x}: {starts:x?}");
    }
    Ok(())
}

#[test]
fn a_leafs_own_debug_break_is_not_padding() -> Result<()> {
    // `breaks.cpp`: `ret`, the leaf's INT3, and the tail a jump of the same
    // leaf reaches follow each other.
    let (map, starts, image) = eh_fixture("breaks_0")?;
    for name in ["joined", "chained"] {
        let leaf = map_function(&map, name);
        let ret = image
            .read_code(leaf, 0x50)?
            .windows(2)
            .position(|bytes| bytes == [0xc3, 0xcc])
            .expect("a return before the INT3");
        let tail = leaf + ret as u64 + 2;
        assert!(starts.contains(&leaf), "{name}: {starts:x?}");
        assert!(!starts.contains(&tail), "{name}: {tail:#x}");
    }
    Ok(())
}

#[test]
fn the_cold_parts_of_leaves_a_profile_guided_build_splits_are_not_functions() -> Result<()> {
    // `cold.cpp`: a jump to the cold part ends the hot part. The FH4 table
    // names `~Held`, an ordinary function that is split like the others.
    let (map, starts, image) = eh_fixture("cold_0")?;
    for name in ["?walk@@", "?flag@@", "??1Held@@"] {
        let leaf = map_function(&map, name);
        let code = image.read_code(leaf, 0x50)?;
        let jump = code
            .windows(6)
            .position(|bytes| bytes[0] == 0xe9 && bytes[5] == 0xcc)
            .expect("the hot part ends in a jump before padding");
        let offset = i32::from_le_bytes(code[jump + 1..jump + 5].try_into()?);
        let cold = (leaf + jump as u64 + 5).wrapping_add_signed(offset.into());
        assert!(cold > leaf + 0x200, "{name}: {cold:#x}");
        assert!(!map.contains(&format!("{cold:016x}")), "{name}: {cold:#x}");
        assert!(starts.contains(&leaf), "{name}: {starts:x?}");
        assert!(!starts.contains(&cold), "{name}: {cold:#x}");
    }
    Ok(())
}

#[test]
fn a_jump_to_another_part_of_a_cleanup_funclet_starts_no_function() -> Result<()> {
    // `funclets_fh3.dll` with other code in the 16 bytes of a cleanup
    // funclet, which only the unwind map names.
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/eh_funclets");
    let map = std::fs::read_to_string(format!("{dir}/funclets_fh3.map"))?;
    let bytes = std::fs::read(format!("{dir}/funclets_fh3.dll"))?;
    let original = Image::open(std::path::Path::new(&format!("{dir}/funclets_fh3.dll")))?;
    let (_, funclet) = map_funclets(&map)
        .into_iter()
        .find(|(name, _)| name.contains("$dtor$"))
        .expect("a cleanup funclet");
    // .text holds the funclet's own bytes once: its file offset.
    let own = original.read_code(funclet - 16, 32)?;
    let place = bytes
        .windows(32)
        .position(|window| window == own)
        .expect("the funclet in the file");
    // Free bytes for a second part: the padding right after the return of
    // `~Guard`, a leaf far before the funclets.
    let guard = map_function(&map, "??1Guard@@");
    let free = original
        .read_code(guard, 0x20)?
        .windows(8)
        .position(|window| window == [0xc3, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc])
        .expect("padding after the return") as u64
        + 1;
    let apart = guard + free;
    let apart_place = place + 16 - (funclet - apart) as usize;
    let scratch = Scratch::new("discovery-funclet-parts");
    let starts = |name: &str, code: &[u8; 16], part: &[u8]| -> Result<Vec<u64>> {
        let mut bytes = bytes.clone();
        put(&mut bytes, place + 16, code);
        put(&mut bytes, apart_place, part);
        let image = Image::open(&scratch.file(name, &bytes))?;
        let found = discovery::discover(&image, DiscoveryLimits::default());
        Ok(found.candidates.iter().map(|c| c.address).collect())
    };

    // test ecx,ecx; je +7; jmp +8; ret; +7: int3; +8: xor eax,eax; ret.
    let mut code = [0xcc_u8; 16];
    put(
        &mut code,
        0,
        &[
            0x85, 0xc9, 0x74, 0x03, 0xeb, 0x02, 0xc3, 0xcc, 0x31, 0xc0, 0xc3,
        ],
    );
    let found = starts("inside.dll", &code, &[])?;
    assert!(found.contains(&funclet), "{found:x?}");
    assert!(!found.contains(&(funclet + 8)), "{found:x?}");

    // test ecx,ecx; je +9; jmp apart; +9: xor eax,eax; ret.
    let mut code = [0xcc_u8; 16];
    put(&mut code, 0, &[0x85, 0xc9, 0x74, 0x05, 0xe9]);
    put(&mut code, 5, &rel32(funclet + 9, apart));
    put(&mut code, 9, &[0x31, 0xc0, 0xc3]);
    // apart: inc ecx; jmp +9: a part of the funclet.
    let mut part = vec![0xff, 0xc1, 0xe9];
    part.extend(rel32(apart + 7, funclet + 9));
    let found = starts("apart.dll", &code, &part)?;
    assert!(found.contains(&funclet), "{found:x?}");
    assert!(!found.contains(&apart), "{found:x?}");

    // apart: inc ecx; ret: a tail call to a function.
    let found = starts("leaf.dll", &code, &[0xff, 0xc1, 0xc3])?;
    assert!(found.contains(&funclet), "{found:x?}");
    assert!(found.contains(&apart), "{found:x?}");
    Ok(())
}
