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
