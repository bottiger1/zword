use super::super::tests::flagged_texts;
use super::*;

/// Only the whole argument is an object's address.
#[test]
fn a_stack_address_is_a_whole_argument() {
    assert_eq!(stack_address("rsp - 0x28"), Some(-0x28));
    assert_eq!(stack_address(" rsp - 8"), Some(-8));
    assert_eq!(stack_address("&local_28"), Some(-0x28));
    assert_eq!(stack_address("&local_28.field_8"), None);
    assert_eq!(stack_address("rsp - 0x28 + i * 4"), None);
    assert_eq!(stack_address("/*?*/ rsp - 0x28"), None);
    assert_eq!(stack_address("rsp + 0x28"), None);
}

/// A named slot whose address a call takes keeps no name: `count = 1;
/// f(rsp - 0x20);` does not say that `f` sees `count`.
#[test]
fn stack_addresses_are_found_with_their_offset() {
    let found = |code| calls::stack_addresses(code, "rsp");
    assert_eq!(found("f(rsp - 0x28);"), [(2, 12, -0x28)]);
    assert_eq!(found("*(uint64_t*)(rsp + 8) = 1;"), [(13, 20, 8)]);
    assert_eq!(found("f(rsp, rspx, rsp - v1)"), [(2, 5, 0), (13, 16, 0)]);
}

/// Members of the alternatives of a union without a name, as a PDB lists
/// them: `union { char a; int b; struct { char c, d; }; }; int e;`.
#[test]
fn ranges_that_overlap_are_shared() {
    assert_eq!(
        overlaps(vec![(0, 1), (0, 4), (0, 1), (1, 2), (4, 8)]),
        [(0, 4)]
    );
    assert_eq!(overlaps(vec![(0, 4), (4, 8), (8, 8), (8, 9)]), []);
    assert_eq!(
        overlaps(vec![(12, 16), (0, 4), (12, 16), (2, 6), (6, 8)]),
        [(0, 6), (12, 16)]
    );
}

/// `Set(M_ON, n)` where the PDB has only `Set::Set(enum mode, int)` as a
/// decorated name: the constant is its enumerator. Not where two functions
/// have that address, the call passes another number of values, or one of the
/// parameters goes in a register of its own.
#[test]
fn constants_are_named_by_the_decorated_name_of_a_constructor() {
    let shown = |name: &str, flags: &[(&str, &str)], call: &str| {
        let texts = [
            "uint64_t sub_5000(uint64_t rcx) {",
            call,
            "    return 0;",
            "}",
        ];
        let prototypes = [("0x6300", name)];
        flagged_texts(Abi::WIN64, &prototypes, flags, 0x5000, &[], &texts, None)[1].clone()
    };
    let set = "??0Set@@QEAA@W4mode@@H@Z";
    let text = shown(set, &[], "    sub_6300(rcx, 1, 1);");
    assert!(text.ends_with("(rcx, M_ON, 1);"), "{text}");
    for (name, flags, call) in [
        (
            set,
            &[("0x6300", "another_name")][..],
            "    sub_6300(rcx, 1, 1);",
        ),
        (set, &[], "    sub_6300(rcx, 1);"),
        (set, &[], "    sub_6300(rcx, 1, 1, 1);"),
        (set, &[], "    sub_6300(rcx, v1, 1);"),
        ("??0Set@@QEAA@W4mode@@M@Z", &[], "    sub_6300(rcx, 1, 1);"),
        ("??0Set@@QEAA@W4mode@@ZZ", &[], "    sub_6300(rcx, 1);"),
    ] {
        let text = shown(name, flags, call);
        assert!(!text.contains("M_ON"), "{name} {call}: {text}");
    }
}

/// What a line does to the stack: reads first, then the addresses it hands
/// on, then stores.
#[test]
fn the_uses_of_a_line_are_found() {
    use Use::{Address, Index, Load, Store};
    let fields = [
        ("local_28", "uint64_t"),
        ("local_40", "struct s_1"),
        ("s_1.field_8", "float"),
    ]
    .map(|(name, ty)| (name.to_owned(), ty.to_owned()));
    let fields = HashMap::from(fields);
    for (text, expected) in [
        (
            "    *(uint32_t*)(rsp - 0x28) = *(uint64_t*)(rsp - 0x10);",
            vec![Load(-0x10, -8), Store(-0x28, -0x24)],
        ),
        (
            "    uint32_t v1 = f(rsp - 0x28, 8) + *(uint8_t*)(rsp - 9);",
            vec![Address(-0x28), Load(-9, -8)],
        ),
        (
            "    *(uint32_t*)(rsp - 0x28) += 2;",
            vec![Load(-0x28, -0x24), Store(-0x28, -0x24)],
        ),
        (
            "    if (*(uint32_t*)(rsp - 0x28) <= 2) return;",
            vec![Load(-0x28, -0x24)],
        ),
        (
            "    *(uint32_t*)(rsp - 0x38 + (uint64_t)(v1 & 3) * 4 + 0x20) = v2;",
            vec![Index(-0x18)],
        ),
        ("    uint64_t local_28 = v1;", vec![Store(-0x28, -0x20)]),
        ("    uint64_t local_28;", vec![]),
        ("    struct s_1 local_40;", vec![]),
        ("    return local_28;", vec![Load(-0x28, -0x20)]),
        (
            "    local_28 = local_40.field_8;",
            vec![Load(-0x38, -0x34), Store(-0x28, -0x20)],
        ),
        (
            "    f(&local_40, &local_40.field_8);",
            vec![Address(-0x40), Address(-0x38)],
        ),
        ("    *(uint32_t*)&local_28 = 1;", vec![Store(-0x28, -0x24)]),
        ("    v1 = local_40;", vec![Address(-0x40)]),
        ("    local_30[v1] = 2;", vec![Index(-0x30)]),
        ("    // rsp - 0x28", vec![]),
        ("    f(rcx /* rsp - 0x28 */);", vec![]),
    ] {
        assert_eq!(stack_uses(text, &fields), expected, "{text}");
    }
}

/// A function's address, but not its result or another number.
#[test]
fn a_stored_function_is_found() {
    let sub = "(uint64_t)sub_5000 /* inferred function start */;";
    let place = |text: String| function_stored(&text);
    assert_eq!(
        place(format!("    *(uint64_t*)(rsp - 0x28) = {sub}")),
        Some(-0x28)
    );
    assert_eq!(place(format!("    local_28.field_0 = {sub}")), Some(-0x28));
    assert_eq!(place(format!("    *(uint64_t*)(rcx + 8) = {sub}")), None);
    for value in [
        "(uint64_t)&g_5000",
        "(uint64_t)v1",
        "0x18005000",
        "sub_5000(rcx)",
        "rcx",
    ] {
        assert_eq!(place(format!("    local_28 = {value};")), None, "{value}");
    }
}
