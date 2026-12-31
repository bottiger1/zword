//! Two files in C that each have their own `struct S`, on
//! `tests/fixtures/same_names`: legal C, and cl's prototypes name the class
//! without saying which of the two they mean. In f1.c it has 12 bytes and is
//! passed by the address of a copy, in f2.c 8 bytes, passed as such.

use std::process::Command;

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

/// The readable text of each function under the types of the PDB.
fn typed(name: &str, functions: &[&str]) -> Vec<String> {
    let store = fixtures::Scratch::new(name);
    let image = format!("same_names/{name}.dll");
    let loaded = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .arg("types-load")
        .arg(exports::fixture(&image))
        .arg(exports::fixture(&format!("same_names/{name}.pdb")))
        .arg("--store")
        .arg(&store.0)
        .output()
        .unwrap();
    assert!(
        loaded.status.success(),
        "{}",
        String::from_utf8_lossy(&loaded.stdout)
    );
    functions
        .iter()
        .map(|function| {
            exports::body(&exports::decompile(
                &store.0,
                &image,
                function,
                &["--readable"],
            ))
        })
        .collect()
}

/// RCX holds the two members, not the address of a class of three.
#[test]
fn a_class_of_eight_bytes_is_no_pointer_to_the_other_one() {
    let functions = [
        "f2_a", "f2_b", "f2_c", "f2_d", "f2_e", "f2_f", "f2_g", "f2_i", "f2_j", "f2_l", "f2_m",
    ];
    for name in ["f_o2", "f_od"] {
        for text in typed(name, &functions) {
            assert!(!text.contains("struct S *"), "{name}: {text}");
        }
    }
}

/// `f2_k` calls directly, `f2_h` through members of a structure.
#[test]
fn a_caller_passes_no_pointer_to_the_other_one() {
    for name in ["f_o2", "f_od"] {
        for text in typed(name, &["f2_h", "f2_k"]) {
            assert!(!text.contains("struct S *"), "{name}: {text}");
        }
    }
}

/// `f2_r` returns its class in RAX: it has the one parameter of the source.
#[test]
fn a_class_returned_in_rax_has_no_address() {
    for name in ["f_o2", "f_od"] {
        for text in typed(name, &["f2_r", "f2_t"]) {
            assert!(!text.contains("__return_storage_ptr"), "{name}: {text}");
            assert!(!text.contains("struct S *"), "{name}: {text}");
        }
    }
}

/// Both classes go by address here, but the members of one are not the
/// other's: `s.id` of h1.c is not `c` of h2.c.
#[test]
fn a_class_of_another_file_does_not_name_the_members() {
    for text in typed("h_od", &["h1_s", "h1_u", "h2_s", "h2_c", "h2_u"]) {
        assert!(!text.contains("struct S *"), "{text}");
        assert!(!text.contains("->c"), "{text}");
    }
}
