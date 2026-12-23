//! What the text claims of a constant that equals an address of the image,
//! on `tests/fixtures/number_or_address`.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

fn text(store: &std::path::Path, image: &str, function: &str) -> String {
    exports::body(&exports::decompile(store, image, function, &["--no-pdb"]))
}

/// The loader moves these images, and no relocation patches the code: the
/// numbers of the source, which lie inside the table's addresses, are
/// numbers.
#[test]
fn a_number_equal_to_an_address_stays_a_number() {
    let store = fixtures::Scratch::new("number_moved");
    for image in ["num.so", "num.dll"] {
        for (function, shown) in [
            ("added", " + 0x15678;"),
            ("passed", "taken(0x15678, "),
            ("chosen", "0x15678"),
            ("limit", "0x1567"),
        ] {
            let text = text(&store.0, &format!("number_or_address/{image}"), function);
            assert!(text.contains(shown), "{image} {function}:\n{text}");
            assert!(
                !text.contains("table") && !text.contains("g_"),
                "{image} {function} names an address:\n{text}"
            );
        }
    }
}

/// An address the code computes (RIP-relative) keeps its name, alone, with
/// an offset, and where two of them are stored together.
#[test]
fn an_address_the_code_computes_keeps_its_name() {
    let store = fixtures::Scratch::new("number_proven");
    for (image, function, names) in [
        ("num.so", "keep", ["&table + 0x400)", "&table + 0x800)"]),
        ("num.so", "passed_address", ["&table + 0xc00)", "taken("]),
        ("num.so", "read_table", ["&table + 0x14)", "&table /*"]),
        ("num.dll", "keep", ["&g_13400;", "&g_13800;"]),
        ("num.dll", "passed_address", ["taken(&g_13c00, ", "+ 1"]),
        ("num.dll", "read_table", ["g_13014", "rcx"]),
        ("fixed.dll", "keep", ["&g_403400;", "&g_403800;"]),
        ("fixed.dll", "passed_address", ["taken(&g_403c00, ", "+ 1"]),
    ] {
        let text = text(&store.0, &format!("number_or_address/{image}"), function);
        for name in names {
            assert!(text.contains(name), "{image} {function}: {name}\n{text}");
        }
    }
}

/// At a fixed address nothing tells `x + 0x415678` from `(u64)&table + ..`:
/// the number is right either way, and the name only a comment. What the
/// code reads through is an address.
#[test]
fn a_fixed_image_names_an_unproven_address_in_a_comment() {
    let store = fixtures::Scratch::new("number_fixed");
    for (function, shown) in [
        ("added", "rdi + 0x415678 /* &table + 0x12678 */;"),
        ("passed", "taken(0x415678 /* &table + 0x12678 */, rdi)"),
        ("keep", " = 0x403400 /* &table + 0x400 */;"),
        (
            "passed_address",
            "taken(0x403c00 /* &table + 0xc00 */, rdi)",
        ),
        ("read_table", "(uint64_t)&table /* 0x403000 */"),
    ] {
        let text = text(&store.0, "number_or_address/fixed.elf", function);
        assert!(text.contains(shown), "{function}:\n{text}");
    }
    for function in ["added", "passed", "chosen"] {
        let text = text(&store.0, "number_or_address/fixed.dll", function);
        assert!(text.contains("0x415678") && !text.contains("g_"), "{text}");
    }
}
