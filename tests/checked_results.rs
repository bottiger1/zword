//! Functions with a buffer, on `tests/fixtures/checked_results`: cl (`/GS`)
//! checks the stack cookie between the result and the return. The one caller
//! ignores every result; the source beside the image says which functions
//! return one.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

/// The texts of the functions `calls_all` calls, in the order of the source.
fn shown(name: &str, more: &[&str]) -> Vec<String> {
    let store = fixtures::Scratch::new(&format!("checked_results_{name}"));
    let text = |function: &str| {
        exports::body(&exports::decompile(
            &store.0,
            "checked_results/checked.dll",
            function,
            more,
        ))
    };
    let caller = text("calls_all");
    let called: Vec<&str> = (caller.split("sub_").skip(1))
        .filter_map(|rest| rest.split_once('(').map(|(address, _)| address))
        .collect();
    assert_eq!(called.len(), 9, "{caller}");
    (called.iter())
        .map(|address| text(&format!("0x{address}")))
        .collect()
}

fn header(text: &str) -> &str {
    let header = text.lines().find(|line| line.contains(" sub_"));
    header.unwrap_or_else(|| panic!("{text}"))
}

/// `mov eax, ebx`, `mov al, 1`, `xor eax, eax`: a function that returns
/// nothing sets no register for its caller.
#[test]
fn a_value_set_before_the_check_is_a_result() {
    let texts = shown("values", &["--readable"]);
    for (text, ty) in texts[..5]
        .iter()
        .zip(["uint64_t", "uint8_t", "uint64_t", "uint64_t", "void *"])
    {
        assert!(
            header(text).starts_with(&format!("{ty} /*~*/ sub_")),
            "{text}"
        );
        assert!(!text.contains("return;"), "{text}");
        assert!(!text.contains("/*?*/"), "{text}");
        let line =
            "// return type: unknown (RAX set for the return, before the stack-cookie check; ";
        assert!(text.contains(line), "{text}");
    }
    // `found` is 0 or 1, and returned under that name.
    let found = texts[0].lines().rev().find_map(|line| {
        let value = line.trim().strip_prefix("return ")?;
        value.strip_suffix(';')
    });
    let found = found.unwrap_or_else(|| panic!("{}", texts[0]));
    assert!(texts[0].contains(&format!("{found} = 1;")), "{}", texts[0]);
    assert!(texts[1].contains("return 0;"), "{}", texts[1]);
    assert!(texts[2].contains("return 0;"), "{}", texts[2]);
    assert!(texts[3].contains("return 0;"), "{}", texts[3]);
    assert!(texts[4].contains("return rcx;"), "{}", texts[4]);
}

/// RAX holds what a store took, what a call left or a loop's counter.
#[test]
fn a_leftover_before_the_check_is_no_result() {
    for text in &shown("leftovers", &["--readable"])[5..] {
        assert!(header(text).starts_with("void /*~*/ sub_"), "{text}");
        assert!(!text.contains("before the stack-cookie check"), "{text}");
    }
}

/// The default view claims no type and shows what RAX holds.
#[test]
fn the_default_view_claims_neither() {
    for text in &shown("default", &[])[..5] {
        assert!(header(text).starts_with("/*?*/ uint64_t sub_"), "{text}");
        assert!(text.contains("no caller reads RAX, RDX or XMM0"), "{text}");
        assert!(text.contains("return /*?*/ "), "{text}");
    }
}
