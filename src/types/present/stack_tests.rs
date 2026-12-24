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
