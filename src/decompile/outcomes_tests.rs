//! Expected results are those of C.

use super::decided;

fn of(test: &str, kind: &str, value: &'static str) -> Option<bool> {
    decided(test, &|name| {
        (name == "v1").then(|| (kind.to_owned(), value))
    })
}

#[test]
fn a_value_has_the_type_of_its_variable() {
    assert_eq!(of("v1 == 0xffff", "uint16_t", "0xffff"), Some(true));
    // -1 as an `int` is not 65535.
    assert_eq!(of("v1 == 0xffff", "int16_t", "0xffff"), Some(false));
    assert_eq!(of("(uint16_t)v1 == 0xffff", "int32_t", "-1"), Some(true));
    assert_eq!(of("v1 == 0xffffffff", "int32_t", "-1"), Some(true));
    assert_eq!(of("v1 == 0xffffffff", "int64_t", "-1"), Some(false));
    assert_eq!(of("v1 == -1", "uint32_t", "0xffffffff"), Some(true));
    assert_eq!(of("v1 == -1", "uint8_t", "0xff"), Some(false));
    assert_eq!(of("(int8_t)v1 < 0", "uint32_t", "0x80"), Some(true));
    assert_eq!(of("v1 < 0", "uint32_t", "0x80000000"), Some(false));
    assert_eq!(of("(int32_t)v1 < 0", "uint64_t", "0x80000000"), Some(true));
    // `unsigned` against `int` compares as `unsigned`.
    assert_eq!(of("v1 > 5u", "int32_t", "-1"), Some(true));
    assert_eq!(of("v1 > 5", "int32_t", "-1"), Some(false));
    assert_eq!(of("v1", "bool", "2"), Some(true));
    assert_eq!(of("v1 == 1", "bool", "true"), Some(true));
    assert_eq!(of("!v1", "uint8_t", "0x100"), Some(true));
    assert_eq!(of("v1 == 7 /* a */", "uint32_t", "7"), None);
    assert_eq!(of("v1 != 7", "uint32_t", "7 /* a */"), Some(false));
}

#[test]
fn what_is_not_known_decides_nothing() {
    assert_eq!(of("v1 == v2", "uint32_t", "7"), None);
    assert_eq!(of("*v1 == 0", "uint32_t *", "0"), None);
    assert_eq!(of("v1 == 0", "uint32_t *", "0"), Some(true));
    assert_eq!(of("v1 == 0", "uint32_t *", "8"), None);
    assert_eq!(of("v1 == 0", "float", "0"), None);
    assert_eq!(of("v1 == 0.5f", "uint32_t", "0"), None);
    assert_eq!(of("v1 + 1 == 1", "uint32_t", "0"), None);
    assert_eq!(of("f(v1) == 1", "uint32_t", "0"), None);
    assert_eq!(of("v1 == 0", "uint32_t", "v3"), None);
    assert_eq!(of("v1 == 010", "uint32_t", "8"), None);
    assert_eq!(of("(v1 = 3) == 3", "uint32_t", "0"), None);
}

#[test]
fn a_test_c_does_not_make_may_be_unknown() {
    assert_eq!(of("v1 == 0 || v2 == 0", "uint32_t", "0"), Some(true));
    assert_eq!(of("v1 == 0 && v2 == 0", "uint32_t", "0"), None);
    assert_eq!(of("v2 == 0 || v1 == 0", "uint32_t", "0"), None);
    assert_eq!(of("v1 != 0 && v2 == 0", "uint32_t", "0"), Some(false));
}
