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

const QUOTIENTS_DLL: &str = "signed_types/quotients.dll";
const QUOTIENTS_SO: &str = "signed_types/quotients.so";

const PARTS_DLL: &str = "signed_types/parts.dll";
const PARTS_SO: &str = "signed_types/parts.so";

/// The debug information of `images` into `store`.
fn load_types(store: &std::path::Path, images: [&str; 2]) {
    for image in images {
        let file = exports::fixture(image);
        let mut load = std::process::Command::new(env!("CARGO_BIN_EXE_zword"));
        load.env("ZWORD_SYMBOL_PATH", "")
            .arg("types-load")
            .arg(&file);
        if image.ends_with(".dll") {
            load.arg(file.with_extension("pdb"));
        }
        let output = load.arg("--store").arg(store).output().unwrap();
        assert!(output.status.success(), "{output:?}");
    }
}

/// `(u32)x / 10` of an `int x` that is -1 is 429496729, and `x / 10` is 0:
/// one side of each quotient and rest is an unsigned number, by a cast or as
/// it is declared, with and without debug information.
#[test]
fn a_quotient_of_unsigned_numbers_stays_one() {
    let bare = fixtures::Scratch::new("signed_types_quotients");
    let typed = fixtures::Scratch::new("signed_types_quotients_typed");
    load_types(&typed.0, [QUOTIENTS_DLL, QUOTIENTS_SO]);
    // The divisors that are declared unsigned: `k`, and `p[2]` where no
    // declaration says that it is an `int`.
    let unsigned = [
        "uint32_t rdx",
        "uint32_t rsi",
        "unsigned int k",
        "u32 k",
        "uint32_t field_8",
        "uint32_t field_4",
    ];
    for image in [QUOTIENTS_DLL, QUOTIENTS_SO] {
        let mut quotients = 0;
        for function in [
            "returned",
            "rest",
            "added",
            "taken",
            "masked",
            "indexed",
            "compared",
            "stored",
            "repeated",
            "of_two",
            "rest_of_two",
            "by_unsigned",
            "by_member",
            "of_row",
        ] {
            for (store, more) in [
                (&bare, &["--budget-ms", "600000", "--no-pdb"][..]),
                (&bare, &["--budget-ms", "600000", "--no-pdb", "--readable"]),
                (&typed, &["--budget-ms", "600000"]),
                (&typed, &["--budget-ms", "600000", "--readable"]),
            ] {
                let text = exports::body(&exports::decompile(&store.0, image, function, more));
                let shown = format!("{image} {function} {more:?}:\n{text}");
                let header = if store.0 == typed.0 { "(int *p" } else { "" };
                assert!(function == "of_row" || text.contains(header), "{shown}");
                assert!(text.contains(" int32_t v"), "{shown}");
                for (at, _) in text.match_indices(" / ").chain(text.match_indices(" % ")) {
                    let (left, right) = (&text[..at], &text[at + 3..]);
                    let left = left.rsplit([' ', '(']).next().unwrap();
                    let before = &text[..at - left.len()];
                    let cast = before.ends_with("(uint32_t)")
                        || left.contains("(uint32_t)")
                        || left.starts_with("uint32_t)");
                    let declared = unsigned.iter().any(|declared| {
                        let name = declared.rsplit(' ').next().unwrap();
                        let right = right.split(['+', ')', ';']).next().unwrap().trim();
                        text.contains(declared) && right.ends_with(name)
                    });
                    assert!(
                        cast || right.starts_with("(uint32_t)") || declared,
                        "{shown}"
                    );
                    quotients += 1;
                }
            }
        }
        assert!(quotients >= 40, "{image}: {quotients}");
    }
}

/// An `int` of the debug information is that in the readable header too, not
/// the `int32_t` its reads give it, also where the call at the end takes the
/// whole register.
#[test]
fn a_declared_type_wins_over_one_from_the_reads() {
    let store = fixtures::Scratch::new("signed_types_declared");
    load_types(&store.0, [QUOTIENTS_DLL, QUOTIENTS_SO]);
    for image in [QUOTIENTS_DLL, QUOTIENTS_SO] {
        for function in ["kind", "slow_kind"] {
            let flags = ["--budget-ms", "600000", "--readable"];
            let text = exports::body(&exports::decompile(&store.0, image, function, &flags));
            let header = format!("int {function}(const int c, const int mask, ");
            let text = text.replace("int __cdecl ", "int ");
            assert!(text.contains(&header), "{image}:\n{text}");
        }
    }
}

/// The low 32 bits of a pointer, read with their sign: without debug
/// information the parameter is the `int32_t` the reads show, and with it a
/// pointer of which each read says that it takes those bits
/// (`(int32_t)(uint64_t)whole % 0xf`).
#[test]
fn a_pointer_read_as_an_int_keeps_the_conversion() {
    let store = fixtures::Scratch::new("signed_types_parts");
    load_types(&store.0, [PARTS_DLL, PARTS_SO]);
    for image in [PARTS_DLL, PARTS_SO] {
        for (function, declared) in [
            ("rest_of", "void *whole"),
            ("quotient_of", "Part *whole"),
            ("near", "const char *whole"),
            ("limited", "void *whole"),
            ("of_function", "*whole)(int)"),
            ("of_table", "Part **whole"),
            ("through", "Part &whole"),
            ("widened", "int *whole"),
            ("kept", "void *whole"),
            ("handed", "void *whole"),
        ] {
            // The inferred arguments of the call stand in the way of the
            // prototype there.
            if function == "handed" && image == PARTS_SO {
                continue;
            }
            for view in [&[][..], &["--readable"]] {
                let flags = [&["--budget-ms", "600000"], view].concat();
                let text = exports::body(&exports::decompile(&store.0, image, function, &flags));
                let shown = format!("{image} {function} {view:?}:\n{text}");
                let at = text.find(declared).unwrap_or_else(|| panic!("{shown}")) + declared.len();
                let mut reads = 0;
                for (read, name) in text[at..].match_indices("whole") {
                    // A sum cut to 32 bits, for which its sign is nothing.
                    if text[at + read + name.len()..].starts_with(" + ") {
                        continue;
                    }
                    let before = text[at..at + read].trim_end_matches('&');
                    assert!(before.ends_with("(int32_t)(uint64_t)"), "{shown}");
                    reads += 1;
                }
                assert!(reads > 0, "{shown}");
            }
        }
    }
}
