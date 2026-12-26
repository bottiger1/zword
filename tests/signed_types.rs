//! Numbers of 32 bits declared `int32_t` from their uses, on
//! `tests/fixtures/signed_types`. What is expected follows from `signed.cpp`:
//! an `int` compared, divided, shifted, widened and converted with its sign, a
//! `u32` without one, and every operation that wraps in the source unsigned.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const DLL: &str = "signed_types/signed.dll";
const SO: &str = "signed_types/signed.so";

fn text(store: &std::path::Path, image: &str, function: &str) -> String {
    exports::body(&exports::decompile(
        store,
        image,
        function,
        &["--no-pdb", "--budget-ms", "600000"],
    ))
}

/// `a < b`, `(float)a`, `a / b`, `a >> 1` and `(i64)a` of an `int`.
#[test]
fn a_number_read_with_its_sign_is_an_int() {
    let store = fixtures::Scratch::new("signed_types_int");
    for (function, dll, so) in [
        ("less", "rcx < rdx", "rdi < rsi"),
        ("weight", "(float)rcx", "(float)rdi"),
        ("ratio", "rcx / rdx", "rdi / rsi"),
        ("half", "rcx >> 1", "rdi >> 1"),
        ("widened", "= rcx;", "= rdi;"),
    ] {
        for (image, wanted, parameter) in [(DLL, dll, "int32_t rcx"), (SO, so, "int32_t rdi")] {
            let text = text(&store.0, image, function);
            assert!(text.contains(wanted), "{image} {function}:\n{text}");
            assert!(text.contains(&format!("({parameter}")), "{text}");
            assert!(!text.contains("(int32_t)"), "{image} {function}:\n{text}");
        }
    }
}

/// The same of an `u32`: another number from 0x80000000 on.
#[test]
fn a_number_read_without_a_sign_is_unsigned() {
    let store = fixtures::Scratch::new("signed_types_unsigned");
    for function in [
        "below",
        "unsigned_weight",
        "unsigned_ratio",
        "unsigned_half",
        "unsigned_widened",
    ] {
        for (image, parameter) in [(DLL, "uint32_t rcx"), (SO, "uint32_t rdi")] {
            let text = text(&store.0, image, function);
            assert!(text.contains(&format!("({parameter}")), "{text}");
            assert!(!text.contains("(int32_t"), "{text}");
            assert!(!text.contains(", int32_t"), "{text}");
        }
    }
}

/// `(u32)a * 3`, `(u32)a >> 3` and `(u32)a / 7` beside one `a < b`: `a` is no
/// `int` there. `i++` of the counter that is one: the code adds at 32 bits,
/// and an `int` has no sum past its largest value.
#[test]
fn what_wraps_or_is_unsigned_stays_so() {
    let store = fixtures::Scratch::new("signed_types_wraps");
    for (image, first) in [(DLL, "rcx"), (SO, "rdi")] {
        let both = text(&store.0, image, "both");
        assert!(!both.contains(&format!("(int32_t {first}")), "{both}");
        for wanted in ["* 3", ">> 3", "/ 7"] {
            assert!(both.contains(&format!("{first} {wanted}")), "{both}");
        }
        let longest = text(&store.0, image, "longest");
        assert!(!longest.contains("+ 1;"), "{longest}");
    }
    let longest = text(&store.0, DLL, "longest");
    assert!(longest.contains("v2 = v2 + 1u;"), "{longest}");
    assert!(longest.contains("} while (v2 < rdx);"), "{longest}");
}

/// A byte and a half compared with their signs: the sign is bit 7 or 15.
#[test]
fn a_narrower_number_keeps_the_cast_to_its_width() {
    let store = fixtures::Scratch::new("signed_types_narrow");
    for (function, cast) in [("bytes", "(int8_t)"), ("halves", "(int16_t)")] {
        for image in [DLL, SO] {
            let text = text(&store.0, image, function);
            assert_eq!(text.matches(cast).count(), 2, "{image}:\n{text}");
        }
    }
}

/// Variables one of which is copied to another have one type, so that a copy
/// stays a copy: of the divisor and the rest each is given to the other.
#[test]
fn variables_copied_to_each_other_are_declared_alike() {
    let store = fixtures::Scratch::new("signed_types_copied");
    for image in [DLL, SO] {
        let text = text(&store.0, image, "divisor");
        let mut types = std::collections::HashMap::new();
        for line in text.lines().filter(|line| line.starts_with("    ")) {
            let line = line.trim_start();
            for ty in ["int32_t", "uint32_t"] {
                let Some(names) = line.strip_prefix(ty) else {
                    continue;
                };
                for name in names.split([',', ';']) {
                    let name = name.split(" = ").next().unwrap().trim();
                    types.insert(name.to_owned(), ty);
                }
            }
        }
        let mut copies = 0;
        for line in text.lines() {
            let Some((to, from)) = line.trim().split_once(" = ") else {
                continue;
            };
            let to = to.rsplit(' ').next().unwrap();
            let from = from.trim_end_matches(';');
            if let (Some(to), Some(from)) = (types.get(to), types.get(from)) {
                assert_eq!(to, from, "{image} {line}:\n{text}");
                copies += 1;
            }
        }
        assert!(copies > 0, "{image}:\n{text}");
    }
}
