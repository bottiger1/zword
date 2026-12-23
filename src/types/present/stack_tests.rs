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
