use super::*;

/// notepad.exe 0x1400029f4 (`_vsnwprintf`): spills, the options getter
/// call at +0x20, the arguments moved into place, the common routine call
/// at +0x40, the `-1` clamp.
const VSNWPRINTF: &[u8] = &[
    0x48, 0x89, 0x5c, 0x24, 0x08, // mov [rsp+8], rbx
    0x48, 0x89, 0x6c, 0x24, 0x10, // mov [rsp+0x10], rbp
    0x48, 0x89, 0x74, 0x24, 0x18, // mov [rsp+0x18], rsi
    0x57, // push rdi
    0x48, 0x83, 0xec, 0x30, // sub rsp, 0x30
    0x49, 0x8b, 0xd9, // mov rbx, r9
    0x49, 0x8b, 0xf8, // mov rdi, r8
    0x48, 0x8b, 0xf2, // mov rsi, rdx
    0x48, 0x8b, 0xe9, // mov rbp, rcx
    0xe8, 0xdb, 0xec, 0xff, 0xff, // call getter
    0x48, 0x89, 0x5c, 0x24, 0x28, // mov [rsp+0x28], rbx
    0x4c, 0x8b, 0xcf, // mov r9, rdi
    0x48, 0x83, 0x64, 0x24, 0x20, 0x00, // and qword [rsp+0x20], 0
    0x4c, 0x8b, 0xc6, // mov r8, rsi
    0x48, 0x8b, 0xd5, // mov rdx, rbp
    0x48, 0x8b, 0x08, // mov rcx, [rax]
    0x48, 0x83, 0xc9, 0x01, // or rcx, 1
    0xe8, 0x83, 0xfe, 0xff, 0xff, // call common
    0x48, 0x8b, 0x5c, 0x24, 0x40, // mov rbx, [rsp+0x40]
    0x83, 0xc9, 0xff, // or ecx, -1
    0x48, 0x8b, 0x6c, 0x24, 0x48, // mov rbp, [rsp+0x48]
    0x85, 0xc0, // test eax, eax
    0x48, 0x8b, 0x74, 0x24, 0x50, // mov rsi, [rsp+0x50]
    0x0f, 0x48, 0xc1, // cmovs eax, ecx
    0x48, 0x83, 0xc4, 0x30, // add rsp, 0x30
    0x5f, // pop rdi
    0xc3, // ret
];

fn body(bytes: &[u8]) -> Body {
    decode_body(0x1000, bytes, 0x1000, None).expect("a body")
}

#[test]
fn printf_wrapper_forwards_its_arguments() {
    let body = body(VSNWPRINTF);
    let calls: Vec<usize> = body
        .transfers
        .iter()
        .filter(|transfer| transfer.call)
        .map(|transfer| transfer.at)
        .collect();
    assert_eq!(calls.len(), 2);
    assert!(forwards_to_common(&body, calls[0], calls[1]));
}

#[test]
fn printf_wrapper_with_other_options_or_order_is_not_named() {
    // `or rcx, 2`: _CRT_INTERNAL_PRINTF_STANDARD_SNPRINTF_BEHAVIOR, another
    // wrapper of the same routine.
    let mut other = VSNWPRINTF.to_vec();
    let or = other
        .windows(4)
        .position(|w| w == [0x48, 0x83, 0xc9, 0x01])
        .unwrap();
    other[or + 3] = 0x02;
    let body_other = body(&other);
    let calls: Vec<usize> = body_other.transfers.iter().map(|t| t.at).collect();
    assert!(!forwards_to_common(&body_other, calls[0], calls[1]));
    // Buffer and count swapped (`mov rdx, rsi; mov r8, rbp`).
    let mut swapped = VSNWPRINTF.to_vec();
    let r8 = swapped
        .windows(3)
        .position(|w| w == [0x4c, 0x8b, 0xc6])
        .unwrap();
    swapped[r8..r8 + 3].copy_from_slice(&[0x4c, 0x8b, 0xc5]); // mov r8, rbp
    let rdx = swapped
        .windows(3)
        .position(|w| w == [0x48, 0x8b, 0xd5])
        .unwrap();
    swapped[rdx..rdx + 3].copy_from_slice(&[0x48, 0x8b, 0xd6]); // mov rdx, rsi
    let body_swapped = body(&swapped);
    let calls: Vec<usize> = body_swapped.transfers.iter().map(|t| t.at).collect();
    assert!(!forwards_to_common(&body_swapped, calls[0], calls[1]));
}

#[test]
fn bodies_end_after_the_last_forward_branch() {
    // notepad.exe 0x140001c24 (`_onexit`): a forward jne and jmp, two
    // calls, then the return.
    let bytes = [
        0x53, // push rbx
        0x48, 0x83, 0xec, 0x20, // sub rsp, 0x20
        0x48, 0x83, 0x3d, 0xae, 0x30, 0x03, 0x00, 0xff, // cmp qword [rip+..], -1
        0x48, 0x8b, 0xd9, // mov rbx, rcx
        0x75, 0x07, // jne +7
        0xe8, 0xbc, 0x0c, 0x00, 0x00, // call
        0xeb, 0x11, // jmp +0x11
        0x48, 0x8b, 0xd3, // mov rdx, rbx
        0x48, 0x8d, 0x0d, 0x98, 0x30, 0x03, 0x00, // lea rcx, [rip+..]
        0xe8, 0xff, 0x0c, 0x00, 0x00, // call
        0x33, 0xd2, // xor edx, edx
        0x85, 0xc0, // test eax, eax
        0x48, 0x0f, 0x44, 0xd3, // cmove rdx, rbx
        0x48, 0x8b, 0xc2, // mov rax, rdx
        0x48, 0x83, 0xc4, 0x20, // add rsp, 0x20
        0x5b, // pop rbx
        0xc3, // ret
        0xcc, 0xcc,
    ];
    let body = body(&bytes);
    assert_eq!(body.instructions.last().unwrap().code(), Code::Retnq);
    let calls = body.transfers.iter().filter(|t| t.call).count();
    assert_eq!((body.transfers.len(), calls), (2, 2));
    assert!(body.instructions.iter().any(|instruction| {
        instruction.code() == Code::Cmp_rm64_imm8 && instruction.immediate8to64() == -1
    }));
}

#[test]
fn private_ucrt_names_are_the_library_names() {
    assert_eq!(library_name("_o__crt_atexit"), "_crt_atexit");
    assert_eq!(library_name("_o_free"), "free");
    assert_eq!(library_name("_onexit"), "_onexit");
    assert_eq!(library_name("_o_"), "_o_");
}

/// shell32.dll 0x18019cad0, a scalar deleting destructor: the destructor
/// call, then `test bl, 1; je; mov edx, 0x38; mov rcx, rdi; call delete`.
const DELETING_DESTRUCTOR: &[u8] = &[
    0x48, 0x89, 0x5c, 0x24, 0x08, 0x57, 0x48, 0x83, 0xec, 0x20, 0x8b, 0xda, 0x48, 0x8b, 0xf9, 0xe8,
    0xf8, 0x22, 0x19, 0x00, 0xf6, 0xc3, 0x01, 0x74, 0x0d, 0xba, 0x38, 0x00, 0x00, 0x00, 0x48, 0x8b,
    0xcf, 0xe8, 0x22, 0x59, 0x05, 0x00, 0x48, 0x8b, 0x5c, 0x24, 0x30, 0x48, 0x8b, 0xc7, 0x48, 0x83,
    0xc4, 0x20, 0x5f, 0xc3,
];

#[test]
fn deleting_destructors_count_their_delete_call_only() {
    let base = 0x18019cad0;
    let body = decode_body(base, DELETING_DESTRUCTOR, base, None).unwrap();
    let mut callers = HashMap::new();
    delete_callers(std::slice::from_ref(&body), &mut callers);
    // The guarded call with the size, not the destructor call before it.
    assert_eq!(callers.len(), 1);
    assert_eq!(callers[&0x1801f2418], BTreeSet::from([base]));
    // A vector deleting destructor also tests bit 1: not counted.
    let mut vector = DELETING_DESTRUCTOR.to_vec();
    vector.splice(20..20, [0xf6, 0xc3, 0x02, 0x90, 0x90, 0x90, 0x90]);
    // Keep the branch and the calls' targets: the inserted bytes shift the
    // calls, whose rel32 targets are not checked here.
    let body = decode_body(base, &vector, base, None).unwrap();
    let mut callers = HashMap::new();
    delete_callers(std::slice::from_ref(&body), &mut callers);
    assert!(callers.is_empty());
}

#[test]
fn rules_declare_their_routines_parameters() {
    assert_eq!(parameters("msvc_atexit"), Some(1));
    assert_eq!(parameters("msvc_sized_delete"), Some(2));
    assert_eq!(parameters("msvc_initterm"), Some(2));
    assert_eq!(parameters("ucrt_crt_atexit"), Some(1));
    assert_eq!(parameters("ucrt_register_onexit_function"), Some(2));
    assert_eq!(parameters("ucrt_vsnprintf"), Some(4));
    assert_eq!(parameters("tracelogging_write_transfer"), Some(6));
    assert_eq!(parameters("gcc_crtstuff"), Some(0));
    assert_eq!(parameters("no_such_rule"), None);
}

/// The Microsoft x64 stack probe as the runtime's object encodes it.
const STACK_PROBE: &str = concat!(
    "4883ec10",           // sub rsp, 0x10
    "4c891424",           // mov [rsp], r10
    "4c895c2408",         // mov [rsp+8], r11
    "4d33db",             // xor r11, r11
    "4c8d542418",         // lea r10, [rsp+0x18]
    "4c2bd0",             // sub r10, rax
    "4d0f42d3",           // cmovb r10, r11
    "654c8b1c2510000000", // mov r11, gs:[0x10]
    "4d3bd3",             // cmp r10, r11
    "7316",               // jae done
    "664181e200f0",       // and r10w, 0xf000
    "4d8d9b00f0ffff",     // next: lea r11, [r11-0x1000]
    "41c60300",           // mov byte [r11], 0
    "4d3bd3",             // cmp r10, r11
    "75f0",               // jne next
    "4c8b1424",           // done: mov r10, [rsp]
    "4c8b5c2408",         // mov r11, [rsp+8]
    "4883c410",           // add rsp, 0x10
    "c3",                 // ret
);

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

#[test]
fn the_msvc_x64_stack_probe_is_recognised_by_its_whole_body() {
    let at = 0x1_4000_2000;
    assert!(is_msvc_x64_stack_probe(at, &hex(STACK_PROBE)));
    // Another assembler's encodings of the same instructions (tests/
    // fixtures/stack_probe).
    let other = "4883ec104c8914244c895c24084d31db4c8d5424184929c24d0f42d3654c8b1c25100000004d39da7316664181e200f04d8d9b00f0ffff41c603004d39da75f04c8b14244c8b5c24084883c410c3";
    assert!(is_msvc_x64_stack_probe(at, &hex(other)));
    // The system libraries' form: a read of each page, `jb next`.
    let read = STACK_PROBE
        .replace("41c60300", "45841b")
        .replace("75f0", "72f1")
        .replace("7316", "7315");
    assert!(is_msvc_x64_stack_probe(at, &hex(&read)));
    // R11 is not restored, RAX is replaced: another routine.
    let replaced = STACK_PROBE.replace("4c8b5c2408", "488b442408");
    assert!(!is_msvc_x64_stack_probe(at, &hex(&replaced)));
    // The loop goes back to the wrong place.
    let looped = STACK_PROBE.replace("75f0", "75ec");
    assert!(!is_msvc_x64_stack_probe(at, &hex(&looped)));
    // A store into the frame's slots of another size, or no return.
    assert!(!is_msvc_x64_stack_probe(
        at,
        &hex(&STACK_PROBE[..STACK_PROBE.len() - 2])
    ));
    assert_eq!(
        msvc_x64_helper_at(at, &hex(STACK_PROBE), None),
        Some(MsvcX64Helper::StackProbe)
    );
}

/// compiler-rt's `___chkstk_ms` (tests/fixtures/mingw_probe).
const MINGW_PROBE: &str = concat!(
    "51",             // push rcx
    "50",             // push rax
    "483d00100000",   // cmp rax, 0x1000
    "488d4c2418",     // lea rcx, [rsp+0x18]
    "7218",           // jb last
    "4881e900100000", // next: sub rcx, 0x1000
    "488509",         // test [rcx], rcx
    "482d00100000",   // sub rax, 0x1000
    "483d00100000",   // cmp rax, 0x1000
    "77e8",           // ja next
    "4829c1",         // last: sub rcx, rax
    "488509",         // test [rcx], rcx
    "58",             // pop rax
    "59",             // pop rcx
    "c3",             // ret
);

#[test]
fn the_mingw_x64_stack_probe_is_recognised_by_its_whole_body() {
    let at = 0x1_8000_10d8;
    assert!(is_mingw_x64_stack_probe(at, &hex(MINGW_PROBE)));
    assert_eq!(
        msvc_x64_helper_at(at, &hex(MINGW_PROBE), None),
        Some(MsvcX64Helper::MingwStackProbe)
    );
    // libgcc's form touches each page by `or qword ptr [rcx], 0`.
    let libgcc = MINGW_PROBE
        .replace("488509", "48830900")
        .replace("7218", "7219")
        .replace("77e8", "77e7");
    assert!(is_mingw_x64_stack_probe(at, &hex(&libgcc)));
    // One touch of each kind: another routine.
    let mixed = MINGW_PROBE
        .replacen("488509", "48830900", 1)
        .replace("7218", "7219")
        .replace("77e8", "77e7");
    assert!(!is_mingw_x64_stack_probe(at, &hex(&mixed)));
    // RAX popped into RCX: the size comes back in place of the register.
    let swapped = MINGW_PROBE.replace("5859c3", "5958c3");
    assert!(!is_mingw_x64_stack_probe(at, &hex(&swapped)));
    // The loop goes back to the wrong place, or no return.
    let looped = MINGW_PROBE.replace("77e8", "77ef");
    assert!(!is_mingw_x64_stack_probe(at, &hex(&looped)));
    assert!(!is_mingw_x64_stack_probe(
        at,
        &hex(&MINGW_PROBE[..MINGW_PROBE.len() - 2])
    ));
    // The MSVC probe is not the MinGW one.
    assert!(!is_mingw_x64_stack_probe(at, &hex(STACK_PROBE)));
}

/// The Microsoft x64 stack-cookie check.
const COOKIE_CHECK: &str = concat!(
    "483b0dc92e0000", // cmp rcx, [rip+cookie]
    "7510",           // jne fail
    "48c1c110",       // rol rcx, 0x10
    "66f7c1ffff",     // test cx, 0xffff
    "7501",           // jne restore
    "c3",             // ret
    "48c1c910",       // restore: ror rcx, 0x10
    "e9d2ffffff",     // fail: jmp report
);

#[test]
fn the_msvc_x64_cookie_check_is_recognised_by_its_body_and_cookie() {
    let at = 0x1_8000_1130;
    // `cmp rcx, [rip+0x2ec9]` ends at 0x1_8000_1137.
    let cookie = Some(0x1_8000_4000);
    assert!(is_msvc_x64_cookie_check(at, &hex(COOKIE_CHECK), cookie));
    // Another global than the load configuration's cookie, or no cookie.
    assert!(!is_msvc_x64_cookie_check(
        at,
        &hex(COOKIE_CHECK),
        Some(0x1_8000_4008)
    ));
    assert!(!is_msvc_x64_cookie_check(at, &hex(COOKIE_CHECK), None));
    // The MPX form: `bnd` on the branches and the return.
    let bnd = "483b0dc92e0000f2751248c1c11066f7c1fffff27502f2c348c1c910f2e9d2ffffff";
    assert!(is_msvc_x64_cookie_check(at, &hex(bnd), cookie));
    // Rotated by another amount, or a return in place of the report.
    let rotated = COOKIE_CHECK.replace("48c1c110", "48c1c108");
    assert!(!is_msvc_x64_cookie_check(at, &hex(&rotated), cookie));
    let returned = COOKIE_CHECK.replace("e9d2ffffff", "c3cccccccc");
    assert!(!is_msvc_x64_cookie_check(at, &hex(&returned), cookie));
    assert_eq!(
        msvc_x64_helper_at(at, &hex(COOKIE_CHECK), cookie),
        Some(MsvcX64Helper::CookieCheck)
    );
    assert_eq!(msvc_x64_helper_at(at, &hex(COOKIE_CHECK), None), None);
    assert_eq!(
        msvc_x64_helper_at(at, &hex(STACK_PROBE), None),
        Some(MsvcX64Helper::StackProbe)
    );
}

/// `_initterm` as MSVC compiles `initterm.cpp`, calling RAX directly.
const INITTERM: &str = concat!(
    "483bca",     // cmp rcx, rdx
    "742d",       // je done
    "48895c2408", // mov [rsp+8], rbx
    "57",         // push rdi
    "4883ec20",   // sub rsp, 0x20
    "488bfa",     // mov rdi, rdx
    "488bd9",     // mov rbx, rcx
    "488b03",     // next: mov rax, [rbx]
    "4885c0",     // test rax, rax
    "7402",       // je skip
    "ffd0",       // call rax
    "4883c308",   // skip: add rbx, 8
    "483bdf",     // cmp rbx, rdi
    "75ed",       // jne next
    "488b5c2430", // mov rbx, [rsp+0x30]
    "4883c420",   // add rsp, 0x20
    "5f",         // pop rdi
    "c3",         // done: ret
);

/// `_initterm_e`, the same way.
const INITTERM_E: &str = concat!(
    "48895c2408", // mov [rsp+8], rbx
    "57",         // push rdi
    "4883ec20",   // sub rsp, 0x20
    "488bfa",     // mov rdi, rdx
    "488bd9",     // mov rbx, rcx
    "483bca",     // cmp rcx, rdx
    "7417",       // test: je zero
    "488b03",     // next: mov rax, [rbx]
    "4885c0",     // test rax, rax
    "7406",       // je skip
    "ffd0",       // call rax
    "85c0",       // test eax, eax
    "750b",       // jne out
    "4883c308",   // skip: add rbx, 8
    "483bdf",     // cmp rbx, rdi
    "75e9",       // jne next
    "33c0",       // zero: xor eax, eax
    "488b5c2430", // out: mov rbx, [rsp+0x30]
    "4883c420",   // add rsp, 0x20
    "5f",         // pop rdi
    "c3",         // ret
);

fn form(code: &str, dispatches: bool) -> Option<bool> {
    initterm_form(&body(&hex(code)).instructions, &|call| {
        dispatches && call.code() == Code::Call_rm64
    })
}

#[test]
fn initterm_is_recognised_by_its_whole_body() {
    assert_eq!(form(INITTERM, true), Some(false));
    assert_eq!(form(INITTERM_E, true), Some(true));
    // The loop back through the first test, and an XFG type hash before
    // the call (offsets moved by its ten bytes).
    let through_test = INITTERM_E.replace("75e933c0", "ebe733c0");
    assert_eq!(form(&through_test, true), Some(true));
    let hashed = INITTERM_E
        .replace("7417", "7421")
        .replace("7406ffd0", "741049ba0807060504030201ffd0")
        .replace("75e9", "75df");
    assert_eq!(form(&hashed, true), Some(true));
    // A call that is not one of RAX.
    assert_eq!(form(INITTERM, false), None);
    // A step of four bytes, a result kept, or `_initterm_e` without its
    // test: other routines.
    assert_eq!(form(&INITTERM.replace("4883c308", "4883c304"), true), None);
    let kept = INITTERM
        .replace("742d", "7430")
        .replace("7402ffd0", "7405ffd0488903")
        .replace("75ed", "75ea");
    assert_eq!(form(&kept, true), None);
    let untested = INITTERM_E.replace("85c0750b", "90909090");
    assert_eq!(form(&untested, true), None);
}

/// musl's `setjmp`: the saves, the caller's stack pointer and the return
/// address (tests/fixtures/returns_twice).
const SETJMP: &str = concat!(
    "48891f",     // mov [rdi], rbx
    "48896f08",   // mov [rdi+8], rbp
    "4c896710",   // mov [rdi+0x10], r12
    "4c896f18",   // mov [rdi+0x18], r13
    "4c897720",   // mov [rdi+0x20], r14
    "4c897f28",   // mov [rdi+0x28], r15
    "488d542408", // lea rdx, [rsp+8]
    "48895730",   // mov [rdi+0x30], rdx
    "488b1424",   // mov rdx, [rsp]
    "48895738",   // mov [rdi+0x38], rdx
    "31c0",       // xor eax, eax
    "c3",         // ret
);

/// The Microsoft run-time library's `__intrinsic_setjmp`.
const MSVC_SETJMP: &str = concat!(
    "488911",       // mov [rcx], rdx
    "48895908",     // mov [rcx+8], rbx
    "48896918",     // mov [rcx+0x18], rbp
    "48897120",     // mov [rcx+0x20], rsi
    "48897928",     // mov [rcx+0x28], rdi
    "4c896130",     // mov [rcx+0x30], r12
    "4c896938",     // mov [rcx+0x38], r13
    "4c897140",     // mov [rcx+0x40], r14
    "4c897948",     // mov [rcx+0x48], r15
    "4c8d442408",   // lea r8, [rsp+8]
    "4c894110",     // mov [rcx+0x10], r8
    "4c8b0424",     // mov r8, [rsp]
    "4c894150",     // mov [rcx+0x50], r8
    "0fae5958",     // stmxcsr [rcx+0x58]
    "d9795c",       // fnstcw [rcx+0x5c]
    "660f7f7160",   // movdqa [rcx+0x60], xmm6
    "66440f7fb9f0", // movdqa [rcx+0xf0], xmm15
    "000000",
    "33c0", // xor eax, eax
    "c3",   // ret
);

fn is_setjmp(code: &str, microsoft: bool) -> bool {
    let at = 0x40_1000;
    let code = hex(code);
    returns_twice_in(at, microsoft, &mut |from, length| {
        let from = usize::try_from(from.checked_sub(at)?).ok()?;
        let rest = code.get(from..)?;
        Some(rest[..rest.len().min(length)].to_vec())
    })
}

#[test]
fn setjmp_is_recognised_by_what_it_stores() {
    assert!(is_setjmp(SETJMP, false));
    assert!(is_setjmp(MSVC_SETJMP, true));
    // Its first argument is elsewhere under the other convention.
    assert!(!is_setjmp(SETJMP, true));
    assert!(!is_setjmp(MSVC_SETJMP, false));
    // `xor esi, esi; jmp` to it, forwards and back, as `_setjmp` does.
    assert!(is_setjmp(&format!("31f6e900000000{SETJMP}"), false));
    assert!(is_setjmp(
        &format!("eb{:02x}{SETJMP}31f6e9{}", SETJMP.len() / 2, "ceffffff"),
        false
    ));
    // Every stored value counts: a register, the stack pointer, the return
    // address left out or not the one at entry.
    for (from, to) in [
        ("4c897f28", "90909090"),
        ("48895730", "90909090"),
        ("48895738", "90909090"),
        // lea rdx, [rsp+0x40]; mov rdx, [rsp+8 bytes on]; mov r15, r14 first.
        ("488d542408", "488d542440"),
        ("488b1424", "488b5424089090"),
        ("48891f", "4c89f348891f"),
        // Through another argument, or into the frame.
        ("48891f", "48891e"),
        ("48896f08", "48896c2408"),
        // The result is an address.
        ("31c0", "4889f8"),
        // A call before the stores are done.
        ("48895738", "e80000000048895738"),
    ] {
        let other = SETJMP.replacen(from, to, 1);
        assert_ne!(other, SETJMP);
        assert!(!is_setjmp(&other, false), "{from} -> {to}");
    }
    // A switch of contexts: the same stores, then the other context's stack
    // pointer (`mov rsp, [rsi+0x30]; mov rcx, [rsi+0x38]; push rcx`).
    let switch = SETJMP.replace("31c0c3", "488b6630488b4e385131c0c3");
    assert!(!is_setjmp(&switch, false));
    // Loops and code that ends are given up.
    assert!(!is_setjmp("ebfe", false));
    assert!(!is_setjmp("74fe74fc", false));
    assert!(!is_setjmp(&SETJMP[..SETJMP.len() - 6], false));
}

/// The C libraries' own, with the functions around it, in stripped images
/// (addresses from the linker's symbols).
#[test]
fn setjmp_is_recognised_in_stripped_images() {
    for (name, twice, once) in [
        (
            "glibc_o2",
            [0x40_12f0, 0x40_1240], // _setjmp, __sigsetjmp
            // with_global, with_local, with_mask, with_other, keeps
            [0x40_1050, 0x40_10b0, 0x40_1120, 0x40_11b0, 0x40_1190],
        ),
        (
            "glibc_o0",
            [0x40_1350, 0x40_12a0],
            [0x40_1000, 0x40_105f, 0x40_10da, 0x40_1178, 0x40_1147],
        ),
        (
            "musl_o2",
            [0x100_1ce8, 0x100_1d14],
            [0x100_1610, 0x100_1660, 0x100_16c0, 0x100_1740, 0x100_1720],
        ),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/returns_twice")
            .join(name);
        let image = Image::open(&path).unwrap();
        for address in twice {
            assert!(returns_twice(&image, address), "{name} {address:x}");
        }
        for address in once {
            assert!(!returns_twice(&image, address), "{name} {address:x}");
        }
    }
}
