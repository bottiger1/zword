use super::*;
use crate::decompile::emit::tests::{check_traces, run, side, text};
use crate::decompile::ssa_build::tests::{
    based, block, branch, call, compare, constant, function, instruction, load, read, store,
    straight_line, write,
};

/// One instruction per effect at consecutive addresses; a call is marked
/// partial, as the lifter marks it.
fn program(effects: Vec<Effect>) -> FunctionIr {
    straight_line(
        effects
            .into_iter()
            .enumerate()
            .map(|(index, effect)| {
                let status = match effect {
                    Effect::AbiCall { .. } => LiftStatus::Partial,
                    _ => LiftStatus::Exact,
                };
                instruction(0x1000 + index as u64, status, vec![effect])
            })
            .collect(),
    )
}

fn ret() -> Effect {
    Effect::Return { stack_pop_bytes: 0 }
}

const MICROSOFT: &[&str] = &["rcx", "rdx", "r8", "r9", "r10", "r11"];

#[test]
fn a_leaf_callee_keeps_what_it_does_not_write_and_defines_what_it_does() {
    // mov rax, rcx; mov r10, 5; ret. RCX, RDX, R8, R9 and R11 are never
    // written, so every return hands them back; R10 and RAX hold values
    // the callee's own instructions put there.
    let callee = program(vec![
        write("rax", read("rcx")),
        write("r10", constant(5)),
        ret(),
    ]);
    let summary = summarize_ir(&callee, MICROSOFT, false);
    assert_eq!(summary.kept, ["rcx", "rdx", "r8", "r9", "r11"]);
    let mut written = summary.written.clone();
    written.sort();
    assert_eq!(written, ["r10", "rax"]);
}

#[test]
fn a_callee_that_calls_keeps_only_what_the_inner_convention_preserves() {
    // mov r9, 1; call g (Microsoft x64); ret. The inner call may change
    // every volatile register (Microsoft x64 preserves RBX, RBP, RDI, RSI,
    // RSP, R12-R15 and XMM6-15 only), so nothing of the candidates is
    // known to survive, and a callee that calls has no output summary.
    let callee = program(vec![
        write("r9", constant(1)),
        call(CallConvention::MicrosoftX64, None),
        ret(),
    ]);
    assert_eq!(summarize_ir(&callee, MICROSOFT, false), Summary::default());
}

#[test]
fn a_callee_without_a_recovered_return_gives_no_summary() {
    // An instruction the lifter does not model.
    let callee = program(vec![
        Effect::Opaque {
            reason: "x".to_owned(),
        },
        ret(),
    ]);
    assert_eq!(summarize_ir(&callee, MICROSOFT, false), Summary::default());
    // No return at all.
    let callee = program(vec![write("r10", constant(5))]);
    assert_eq!(summarize_ir(&callee, MICROSOFT, false), Summary::default());
}

#[test]
fn preserved_write_distinguishes_all_returns_from_some_returns() {
    let callee = |other: Vec<Effect>| {
        function(vec![
            block(
                0,
                &[2, 8],
                vec![compare(read("x0"), constant(0)), branch(8, Some("ne"))],
            ),
            block(2, &[], vec![write("x21", constant(7)), ret()]),
            block(8, &[], other),
        ])
    };
    let all = summarize_ir(&callee(vec![write("x21", constant(0)), ret()]), &[], true);
    assert_eq!(all.preserved_writes, [("x21", true)]);
    let some = summarize_ir(&callee(vec![ret()]), &[], true);
    assert_eq!(some.preserved_writes, [("x21", false)]);
}

#[test]
fn saved_register_reload_is_not_proven_to_replace_the_entry_value() {
    let callee = program(vec![
        store(based("sp", 16), read("x21")),
        write("x21", constant(7)),
        write("x20", load(based("sp", 16))),
        write("x21", read("x20")),
        ret(),
    ]);
    assert!(summarize_ir(&callee, &[], true).preserved_writes.is_empty());
}

#[test]
fn the_warning_lists_each_callee_and_reads_back() {
    let summaries = BTreeMap::from([
        (0x1000, vec!["rcx".to_owned(), "r10".to_owned()]),
        (0x2000, Vec::new()),
        (0x3000, vec!["x8".to_owned()]),
    ]);
    let texts = warnings(CALLEE_PRESERVES_WARNING_PREFIX, &summaries);
    assert_eq!(texts, ["callee preserves: 0x1000 rcx r10; 0x3000 x8"]);
    let text = &texts[0];
    assert_eq!(
        parse_warning(CALLEE_PRESERVES_WARNING_PREFIX, text),
        [
            (0x1000, vec!["rcx".to_owned(), "r10".to_owned()]),
            (0x3000, vec!["x8".to_owned()]),
        ]
    );
    // Another prefix, and malformed parts, read as nothing.
    assert!(parse_warning(CALLEE_WRITES_WARNING_PREFIX, text).is_empty());
    assert!(parse_warning(CALLEE_PRESERVES_WARNING_PREFIX, "callee preserves: zz; 0x5").is_empty());
    assert!(warnings(CALLEE_WRITES_WARNING_PREFIX, &BTreeMap::new()).is_empty());
}

fn caller() -> FunctionIr {
    // mov r10, 7; call 0x9000; mov [rsp], r10; ret.
    program(vec![
        write("r10", constant(7)),
        call(CallConvention::MicrosoftX64, None),
        store(based("rsp", 0), read("r10")),
        ret(),
    ])
}

#[test]
fn a_register_the_callee_hands_back_keeps_its_value_over_the_call() {
    // Under the convention alone R10 is unknown after the call.
    let plain = run(&caller(), Some(side("pe", "x86_64")));
    assert!(text(&plain).contains("unknown_r10"), "{}", text(&plain));
    // With the callee's summary it still holds 7.
    let mut kept = side("pe", "x86_64");
    kept.kept_across_calls = vec![(0x9000, vec!["r10".to_owned()])];
    let output = run(&caller(), Some(kept));
    let printed = text(&output);
    assert!(!printed.contains("unknown_"), "{printed}");
    assert!(printed.contains("= 7;"), "{printed}");
    assert_eq!(
        output.decompilation.status,
        crate::decompile::DecompilationStatus::Complete,
        "{printed}"
    );
    assert!(check_traces("kept r10", &output.ir, &output) > 0);
    // A summary of another callee changes nothing.
    let mut other = side("pe", "x86_64");
    other.kept_across_calls = vec![(0x9001, vec!["r10".to_owned()])];
    assert!(text(&run(&caller(), Some(other))).contains("unknown_r10"));
}

#[test]
fn kept_calls_are_recognized_only_in_their_own_shape() {
    let mut ir = caller();
    assert_eq!(
        keep_across_calls(&mut ir, &[(0x9000, vec!["r10".to_owned()])]),
        1
    );
    let effects = &ir.blocks[0].instructions[1].effects;
    // The call and R10 kept.
    assert_eq!(effects.len(), 2);
    assert_eq!(kept_call(effects), Some(CallConvention::MicrosoftX64));
    assert_eq!(kept_registers(effects), ["r10"]);
    // A write of another value is not a kept register.
    let mut changed = effects.clone();
    changed[1] = write("r10", constant(1));
    assert_eq!(kept_call(&changed), None);
    // A call alone is not this shape.
    assert_eq!(kept_call(&effects[..1]), None);
}

/// An x86-64 ELF whose one segment maps `code` at 0x1000 (read, execute).
fn elf_image(code: &[u8]) -> (std::path::PathBuf, crate::image::Image) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut bytes = vec![0_u8; 0x100 + code.len()];
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16..18].copy_from_slice(&2_u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&62_u16.to_le_bytes());
    bytes[24..32].copy_from_slice(&0x1000_u64.to_le_bytes());
    bytes[32..40].copy_from_slice(&64_u64.to_le_bytes());
    bytes[54..56].copy_from_slice(&56_u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&1_u16.to_le_bytes());
    bytes[64..68].copy_from_slice(&1_u32.to_le_bytes());
    bytes[68..72].copy_from_slice(&5_u32.to_le_bytes());
    bytes[72..80].copy_from_slice(&0x100_u64.to_le_bytes());
    bytes[80..88].copy_from_slice(&0x1000_u64.to_le_bytes());
    bytes[96..104].copy_from_slice(&(code.len() as u64).to_le_bytes());
    bytes[104..112].copy_from_slice(&(code.len() as u64).to_le_bytes());
    bytes[0x100..].copy_from_slice(code);
    let path = std::env::temp_dir().join(format!(
        "zword-callee-effects-{}-{}.elf",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, bytes).unwrap();
    let image = crate::image::Image::open(&path).unwrap();
    (path, image)
}

/// Bytes the store keeps of one graph warning (`MAX_WARNING_BYTES` in
/// `src/store.rs`): a graph with a longer one is refused.
const STORE_WARNING_BYTES: usize = 512;

#[test]
fn many_summaries_split_into_warnings_the_store_keeps() {
    // 64 callees (the most summarized per function), each handing back all
    // fifteen AArch64 candidates: one warning would be about 4 KiB.
    let registers: Vec<String> = (1..=15).map(|index| format!("x{index}")).collect();
    let summaries: BTreeMap<u64, Vec<String>> = (0..64_u64)
        .map(|index| (0x1_0000_0000 + index * 0x40, registers.clone()))
        .collect();
    let texts = warnings(CALLEE_PRESERVES_WARNING_PREFIX, &summaries);
    assert!(texts.len() > 1, "{texts:?}");
    for text in &texts {
        assert!(text.len() <= STORE_WARNING_BYTES, "{} bytes", text.len());
        assert!(text.starts_with(CALLEE_PRESERVES_WARNING_PREFIX), "{text}");
    }
    // Every callee reads back, once, with its registers.
    let read: Vec<(u64, Vec<String>)> = texts
        .iter()
        .flat_map(|text| parse_warning(CALLEE_PRESERVES_WARNING_PREFIX, text))
        .collect();
    assert_eq!(read, summaries.into_iter().collect::<Vec<_>>());
}

#[test]
fn a_register_reloaded_from_the_stack_is_neither_kept_nor_written() {
    // 0x1000: call 0x1010; ret. 0x1010: push rbx; push rcx; mov ebx, 5;
    // mov ecx, 6; pop rcx; pop rbx; ret. RCX and RBX are restored from the
    // callee's frame: not an output of the callee (the caller's values come
    // back), and not proven kept either, as SSA does not follow the stack.
    // RAX, RDX, RSI, RDI, R8-R11 and the XMM registers are never named: kept.
    let mut code = vec![0xcc_u8; 0x30];
    code[..6].copy_from_slice(&[0xe8, 0x0b, 0, 0, 0, 0xc3]);
    code[0x10..0x1f].copy_from_slice(&[
        0x53, 0x51, 0xbb, 5, 0, 0, 0, 0xb9, 6, 0, 0, 0, 0x59, 0x5b, 0xc3,
    ]);
    let (path, image) = elf_image(&code);
    let (summary, fingerprint) = summarize_uncached(&image, 0x1010);
    drop(image);
    let _ = std::fs::remove_file(path);
    let mut kept: Vec<String> = ["rax", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11"]
        .map(str::to_owned)
        .to_vec();
    kept.extend((0..16).map(|index| format!("xmm{index}")));
    assert_eq!(summary.kept, kept);
    assert!(
        !summary
            .written
            .iter()
            .any(|root| root == "rcx" || root == "rbx"),
        "{summary:?}"
    );
    // The bytes behind the summary: the callee's 15 bytes, one run.
    let runs: Option<Vec<(u64, usize)>> = fingerprint.map(|runs| {
        runs.iter()
            .map(|(address, bytes)| (*address, bytes.len()))
            .collect()
    });
    assert_eq!(runs, Some(vec![(0x1010, 15)]));
}

#[test]
fn a_register_the_callee_computes_is_still_written() {
    // 0x1010: mov ecx, 6; ret. RCX holds the callee's constant at its
    // return: an output.
    let mut code = vec![0xcc_u8; 0x30];
    code[..6].copy_from_slice(&[0xe8, 0x0b, 0, 0, 0, 0xc3]);
    code[0x10..0x16].copy_from_slice(&[0xb9, 6, 0, 0, 0, 0xc3]);
    let (path, image) = elf_image(&code);
    let (summary, _) = summarize_uncached(&image, 0x1010);
    drop(image);
    let _ = std::fs::remove_file(path);
    assert!(
        summary.written.iter().any(|root| root == "rcx"),
        "{summary:?}"
    );
    assert!(!summary.kept.contains(&"rcx"), "{summary:?}");
}

/// What the graph of a caller at 0x1000 that names every register says of a
/// callee at 0x1200 (`other` is at 0x1300): the registers each hands back, and
/// those it leaves its own value in. The caller is `movaps xmm1, xmm2;
/// movaps xmm3, xmm0; call 0x1200; ret`.
fn evidence(callee: &[u8], other: &[u8]) -> (Vec<String>, Vec<String>) {
    let mut code = vec![0xcc_u8; 0x400];
    let caller = [
        0x0f, 0x28, 0xca, 0x0f, 0x28, 0xd8, 0xe8, 0xf5, 0x01, 0, 0, 0xc3,
    ];
    code[..caller.len()].copy_from_slice(&caller);
    code[0x200..0x200 + callee.len()].copy_from_slice(callee);
    code[0x300..0x300 + other.len()].copy_from_slice(other);
    let (path, image) = elf_image(&code);
    let graph = crate::analysis::analyze_function_with_profile(
        &image,
        0x1000,
        crate::analysis::Limits {
            max_instructions: 64,
            max_blocks: 8,
        },
        crate::analysis::AnalysisProfile::Current,
        None,
    )
    .unwrap();
    drop(image);
    let _ = std::fs::remove_file(&path);
    let of = |prefix: &str| {
        graph
            .warnings
            .iter()
            .flat_map(|warning| parse_warning(prefix, warning))
            .filter(|(callee, _)| *callee == 0x1200)
            .flat_map(|(_, registers)| registers)
            .filter(|register| register != "flags")
            .collect()
    };
    (
        of(CALLEE_PRESERVES_WARNING_PREFIX),
        of(CALLEE_WRITES_WARNING_PREFIX),
    )
}

#[test]
fn a_vector_register_is_kept_whole_or_not_at_all() {
    let all = ["xmm1", "xmm2", "xmm3"];
    let but_first = ["xmm2", "xmm3"];
    let but_last = ["xmm1", "xmm2"];
    let none: [&str; 0] = [];
    let ret = [0xc3_u8];
    for (what, callee, other, kept, written) in [
        ("ret", &ret[..], &ret[..], &all[..], &none[..]),
        // XMM0 is the result: neither list names it.
        (
            "xorps xmm0, xmm0",
            &[0x0f, 0x57, 0xc0, 0xc3],
            &ret,
            &all,
            &none,
        ),
        (
            "movss xmm3, xmm0: the low lane alone",
            &[0xf3, 0x0f, 0x10, 0xd8, 0xc3],
            &ret,
            &but_last,
            &["xmm3"],
        ),
        (
            "movlps xmm3, [rdi]: the low half",
            &[0x0f, 0x12, 0x1f, 0xc3],
            &ret,
            &but_last,
            &["xmm3"],
        ),
        (
            "cvtsi2ss xmm3, edi: the low lane alone",
            &[0xf3, 0x0f, 0x2a, 0xdf, 0xc3],
            &ret,
            &but_last,
            &["xmm3"],
        ),
        ("vzeroupper", &[0xc5, 0xf8, 0x77, 0xc3], &ret, &none, &none),
        // sub rsp, 24; movaps [rsp], xmm1; xorps xmm1, xmm1;
        // movaps xmm1, [rsp]; add rsp, 24; ret
        (
            "saved to the frame and loaded again",
            &[
                0x48, 0x83, 0xec, 0x18, 0x0f, 0x29, 0x0c, 0x24, 0x0f, 0x57, 0xc9, 0x0f, 0x28, 0x0c,
                0x24, 0x48, 0x83, 0xc4, 0x18, 0xc3,
            ],
            &ret,
            &but_first,
            &none,
        ),
        // test edi, edi; je +3; xorps xmm3, xmm3; ret: not kept, and what
        // XMM3 holds after the call is the callee's doing, zero or not.
        (
            "written on one path",
            &[0x85, 0xff, 0x74, 0x03, 0x0f, 0x57, 0xdb, 0xc3],
            &ret,
            &but_last,
            &["xmm3"],
        ),
        // The jump goes to code that is read with the callee (nothing says
        // a function starts there): xorps xmm1, xmm1; ret.
        (
            "a jump to 0x1300",
            &[0xe9, 0xfb, 0, 0, 0],
            &[0x0f, 0x57, 0xc9, 0xc3],
            &but_first,
            &["xmm1"],
        ),
        (
            "a jump out of the image",
            &[0xe9, 0, 0, 0, 0x10],
            &ret,
            &none,
            &none,
        ),
        ("jmp rax", &[0xff, 0xe0], &ret, &none, &none),
        (
            "sub rsp, 8; call rax; add rsp, 8; ret",
            &[
                0x48, 0x83, 0xec, 0x08, 0xff, 0xd0, 0x48, 0x83, 0xc4, 0x08, 0xc3,
            ],
            &ret,
            &none,
            &none,
        ),
        // sub rsp, 8; call 0x1300; add rsp, 8; ret, whose callee is
        // xorps xmm1, xmm1; ret.
        (
            "what the callee's callee writes",
            &[
                0x48, 0x83, 0xec, 0x08, 0xe8, 0xf7, 0, 0, 0, 0x48, 0x83, 0xc4, 0x08, 0xc3,
            ],
            &[0x0f, 0x57, 0xc9, 0xc3],
            &but_first,
            &none,
        ),
    ] {
        let (kept_there, written_there) = evidence(callee, other);
        assert_eq!(kept_there, kept, "{what}: kept");
        assert_eq!(written_there, written, "{what}: written");
    }
}

#[test]
fn a_cached_summary_is_not_reused_for_a_patched_copy() {
    // Two images with one layout and the same entry bytes; their callee at
    // 0x1010 starts with 64 one-byte NOPs in both, then is RET in the first
    // and `mov ecx, 6; ret` in the second. Under System V the first hands
    // RCX back; the second does not.
    let mut code = vec![0xcc_u8; 0x70];
    code[..6].copy_from_slice(&[0xe8, 0x0b, 0, 0, 0, 0xc3]);
    code[0x10..0x50].fill(0x90);
    let mut original = code.clone();
    original[0x50] = 0xc3;
    let mut patched = code;
    patched[0x50..0x56].copy_from_slice(&[0xb9, 6, 0, 0, 0, 0xc3]);
    let (first_path, first) = elf_image(&original);
    let (second_path, second) = elf_image(&patched);
    let key = image_key(&first);
    assert_eq!(key, image_key(&second), "the images share a cache key");
    let kept_first = summarize(&first, key, 0x1010).kept;
    let kept_second = summarize(&second, key, 0x1010).kept;
    // And back: the first image's summary is computed again.
    let kept_again = summarize(&first, key, 0x1010).kept;
    drop((first, second));
    let _ = std::fs::remove_file(first_path);
    let _ = std::fs::remove_file(second_path);
    assert!(kept_first.contains(&"rcx"), "{kept_first:?}");
    assert!(!kept_second.contains(&"rcx"), "{kept_second:?}");
    assert_eq!(kept_again, kept_first);
}

/// The image of `path` read through a paged verified capture of it.
fn captured(path: &std::path::Path) -> crate::image::Image {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).unwrap();
    let pages = crate::image::input::PagedSnapshot::capture(
        std::fs::File::open(path).unwrap(),
        bytes.len() as u64,
        &format!("{:x}", Sha256::digest(&bytes)),
        16,
    )
    .unwrap();
    crate::image::Image::open_paged_snapshot(path, pages).unwrap()
}

#[test]
fn a_verified_capture_caches_summaries_without_a_copy_of_the_callee() {
    // The images of `a_cached_summary_is_not_reused_for_a_patched_copy`,
    // each read through its own verified capture: one layout, one entry,
    // and a callee at 0x1010 that hands RCX back in the first only.
    let mut code = vec![0xcc_u8; 0x70];
    code[..6].copy_from_slice(&[0xe8, 0x0b, 0, 0, 0, 0xc3]);
    code[0x10..0x50].fill(0x90);
    let mut original = code.clone();
    original[0x50] = 0xc3;
    let mut patched = code;
    patched[0x50..0x56].copy_from_slice(&[0xb9, 6, 0, 0, 0, 0xc3]);
    let (first_path, file_image) = elf_image(&original);
    let (second_path, _) = elf_image(&patched);
    let (first, second) = (captured(&first_path), captured(&second_path));
    let worker = first.owned_snapshot().unwrap().open().unwrap();
    assert_eq!(worker.verified_capture_id(), first.verified_capture_id());
    let key = image_key(&first);
    assert_eq!(key, image_key(&second), "the images share a layout key");
    assert_ne!(first.verified_capture_id(), second.verified_capture_id());
    assert_eq!(file_image.verified_capture_id(), None);

    let held = || {
        CACHE.with(|cache| {
            let cache = cache.borrow();
            let entry = cache.summaries.get(&(0x1010, NESTED_DEPTH)).cloned();
            (cache.capture, cache.bytes, entry)
        })
    };
    let from_file = summarize(&file_image, key, 0x1010);
    let (capture, bytes, entry) = held();
    assert_eq!(capture, None);
    assert!(bytes >= 0x41, "a file's summary keeps the callee's bytes");
    assert_eq!(entry.map(|(fingerprint, _)| fingerprint.len()), Some(1));

    // The capture answers the same, and keeps the summary alone.
    let kept_first = summarize(&first, key, 0x1010);
    assert_eq!(kept_first, from_file);
    assert!(kept_first.kept.contains(&"rcx"), "{kept_first:?}");
    let (capture, bytes, entry) = held();
    assert_eq!(capture, first.verified_capture_id());
    assert_eq!(bytes, 0);
    assert_eq!(
        entry,
        Some((Arc::new(Vec::new()), kept_first.clone())),
        "cached with an empty fingerprint"
    );
    // The patched copy has its own identity and its own summary; going
    // back computes the first again.
    let kept_second = summarize(&second, key, 0x1010);
    assert!(!kept_second.kept.contains(&"rcx"), "{kept_second:?}");
    assert_eq!(held().0, second.verified_capture_id());
    assert_eq!(summarize(&first, key, 0x1010), kept_first);

    // A second handle of one capture reuses the entry even after the file
    // is gone: nothing is read to confirm it.
    drop(first);
    let _ = std::fs::remove_file(&first_path);
    let _ = std::fs::remove_file(&second_path);
    let before = held();
    assert_eq!(before.0, worker.verified_capture_id());
    assert_eq!(summarize(&worker, key, 0x1010), kept_first);
    assert_eq!(held(), before);
}

#[test]
fn a_summary_computed_while_a_read_failed_is_not_cached() {
    use sha2::{Digest, Sha256};
    // The callee at 0x1010 is 64 NOPs and a RET: it hands RCX back.
    let mut code = vec![0xcc_u8; 0x70];
    code[..6].copy_from_slice(&[0xe8, 0x0b, 0, 0, 0, 0xc3]);
    code[0x10..0x50].fill(0x90);
    code[0x50] = 0xc3;
    let (path, _) = elf_image(&code);
    let bytes = std::fs::read(&path).unwrap();
    let pages = crate::image::input::PagedSnapshot::capture(
        std::fs::File::open(&path).unwrap(),
        bytes.len() as u64,
        &format!("{:x}", Sha256::digest(&bytes)),
        16,
    )
    .unwrap();
    let image =
        crate::image::Image::open_paged_snapshot(&path, std::sync::Arc::clone(&pages)).unwrap();
    let _ = std::fs::remove_file(&path);
    let key = image_key(&image);
    let cached = |target: u64| {
        CACHE.with(|cache| {
            let cache = cache.borrow();
            cache.summaries.contains_key(&(target, NESTED_DEPTH))
        })
    };
    assert_eq!(image.capture_failure(), None);

    // Every read of the callee fails: it is summarized as a callee that is
    // not understood, which hands nothing back. That answer is not kept.
    pages.forget_resident_pages();
    pages.inject_read_failures(usize::MAX);
    let unread = summarize(&image, key, 0x1010);
    assert_eq!(unread, Summary::default());
    let cause = image.capture_failure().expect("the capture is marked");
    assert!(cause.contains("injected page read failure"), "{cause}");
    assert!(!cached(0x1010));

    // Reads work again. The mark stays, the summary is the real one, and
    // it is still not kept for a capture that failed once.
    pages.inject_read_failures(0);
    let read = summarize(&image, key, 0x1010);
    assert!(read.kept.contains(&"rcx"), "{read:?}");
    assert!(image.capture_failure().is_some());
    assert!(!cached(0x1010));
}

#[test]
fn a_caller_of_many_summarized_callees_can_be_stored() {
    // 0x1000: mov rcx, rdx; mov rsi, rdi; mov r8, r9; mov r10, r11; then 40
    // calls, the i-th to a RET at 0x1200 + 0x10 * i; ret. Each callee hands
    // back all eight System V candidates, which the caller names: about
    // 1.5 KiB of evidence, more than one stored warning holds.
    let mut code = vec![0xcc_u8; 0x200 + 0x10 * 40];
    let mut caller = vec![
        0x48, 0x89, 0xd1, 0x48, 0x89, 0xfe, 0x4d, 0x89, 0xc8, 0x4d, 0x89, 0xda,
    ];
    for index in 0..40_u64 {
        let next = 0x1000 + caller.len() as u64 + 5;
        let target = 0x1200 + 0x10 * index;
        let relative = (target as i64 - next as i64) as i32;
        caller.push(0xe8);
        caller.extend(relative.to_le_bytes());
    }
    caller.push(0xc3);
    code[..caller.len()].copy_from_slice(&caller);
    for index in 0..40 {
        code[0x200 + 0x10 * index] = 0xc3;
    }
    let (path, image) = elf_image(&code);
    let graph = crate::analysis::analyze_function_with_profile(
        &image,
        0x1000,
        crate::analysis::Limits {
            max_instructions: 8192,
            max_blocks: 2048,
        },
        crate::analysis::AnalysisProfile::Current,
        None,
    )
    .unwrap();
    drop(image);
    let _ = std::fs::remove_file(&path);
    let evidence: Vec<&String> = graph
        .warnings
        .iter()
        .filter(|warning| warning.starts_with(CALLEE_PRESERVES_WARNING_PREFIX))
        .collect();
    assert!(evidence.len() > 1, "{:?}", graph.warnings);
    for warning in &graph.warnings {
        assert!(warning.len() <= STORE_WARNING_BYTES, "{warning}");
    }
    let summarized: Vec<(u64, Vec<String>)> = evidence
        .iter()
        .flat_map(|warning| parse_warning(CALLEE_PRESERVES_WARNING_PREFIX, warning))
        .collect();
    assert_eq!(summarized.len(), 40);
    assert!(summarized.iter().all(|(_, registers)| registers.len() == 8));
    // The store accepts the graph.
    let root = std::env::temp_dir().join(format!(
        "zword-callee-effects-store-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let binary_id = "ab".repeat(32);
    let staged = crate::store::stage_function(&root, &binary_id, &graph).map(|_| ());
    let _ = std::fs::remove_dir_all(&root);
    assert!(staged.is_ok(), "{staged:?}");
}

#[test]
fn the_summary_cache_stays_within_its_byte_bound() {
    let mut cache = Cache {
        image: 1,
        capture: None,
        summaries: std::collections::HashMap::new(),
        bytes: 0,
    };
    // Fingerprints of 40% of the bound each: the third starts the cache
    // over, so at most two are held at a time.
    let big = |address: u64| Arc::new(vec![(address, vec![0x90_u8; MAX_CACHED_BYTES * 2 / 5])]);
    for target in 0..5_u64 {
        cache.remember((target, 0), big(target), Summary::default());
        assert!(cache.bytes <= MAX_CACHED_BYTES, "{}", cache.bytes);
        assert!(cache.summaries.len() <= 2);
        assert_eq!(
            cache.bytes,
            cache
                .summaries
                .values()
                .map(|(fingerprint, _)| fingerprint_bytes(fingerprint))
                .sum::<usize>()
        );
    }
    // Remembering a callee again replaces its entry.
    cache.remember((4, 0), big(4), Summary::default());
    assert!(cache.summaries.contains_key(&(4, 0)));
    // One larger than the bound is not kept.
    cache.remember(
        (9, 0),
        Arc::new(vec![(9, vec![0; MAX_CACHED_BYTES + 1])]),
        Summary::default(),
    );
    assert!(!cache.summaries.contains_key(&(9, 0)));
    assert!(cache.bytes <= MAX_CACHED_BYTES);
}
