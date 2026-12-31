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

/// The functions of p1.c or q1.cpp, and of p2.c or q2.cpp.
fn of_files(name: &str) -> [&'static [&'static str]; 2] {
    match name.starts_with('p') {
        true => [
            &["p1_read", "p1_write", "p1_local", "p1_array", "p1_box"],
            &[
                "p2_read",
                "p2_write",
                "p2_local",
                "p2_array",
                "p2_crate",
                "p2_global",
                "p2_find",
                "p2_result",
                "p2_cast",
                "p2_value",
                "p2_make",
                "p2_use",
            ],
        ],
        false => [&["q1_a", "q1_b"], &["q2_a", "q2_b", "q2_c", "q2_d"]],
    }
}

const LINKED: [&str; 6] = ["p_o2", "p_od", "pr_o2", "pr_od", "q_o2", "qr_od"];

/// Whether `text` reaches a member `name`.
fn reaches(text: &str, name: &str) -> bool {
    [".", "->"].iter().any(|by| {
        text.match_indices(&format!("{by}{name}"))
            .any(|(at, found)| {
                !text[at + found.len()..]
                    .starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            })
    })
}

/// `struct S` has `w`, `id` and `n` in the one file, `a`, `b` and `c` in the
/// other; `Base` `u` and `v`, `m` and `n`. Whichever is linked first, no
/// parameter, pointer, global, member, result or local of the one file has a
/// member of the other's.
#[test]
fn no_member_is_named_after_the_class_of_the_other_file() {
    for name in LINKED {
        let [first, second] = of_files(name);
        for (functions, others) in [
            (first, ["a", "b", "c", "m"].as_slice()),
            (second, ["w", "id", "u", "v"].as_slice()),
        ] {
            for text in typed(name, functions) {
                for other in others {
                    assert!(!reaches(&text, other), "{name}: {other}: {text}");
                }
            }
        }
    }
}

/// The record of a local or a global says which of the two it is, whatever
/// the order of the link.
#[test]
fn an_object_has_the_members_of_its_own_file() {
    for name in ["p_o2", "p_od", "pr_o2", "pr_od"] {
        for (function, members) in [
            ("p1_local", ["s.id", "s.n"]),
            ("p2_local", ["s.b", "s.c"]),
            ("p2_global", ["p2_one.b", "p2_one.c"]),
        ] {
            let text = &typed(name, &[function])[0];
            for member in members {
                assert!(text.contains(member), "{name}: {member}: {text}");
            }
        }
    }
}

/// Two classes of one size: what both have in the same place is known.
#[test]
fn members_that_both_classes_have_are_named() {
    for name in ["p_o2", "p_od", "pr_o2", "pr_od"] {
        for text in typed(name, &["p1_same", "p2_same"]) {
            assert!(reaches(&text, "k") && reaches(&text, "d"), "{name}: {text}");
            assert!(
                !reaches(&text, "num") && !reaches(&text, "part"),
                "{name}: {text}"
            );
        }
        // A parameter's record says which enum it is.
        let texts = typed(name, &["p1_enum", "p2_enum"]);
        for (text, own, other) in [(&texts[0], "MANY", "LOTS"), (&texts[1], "LOTS", "MANY")] {
            assert!(
                text.contains(own) && !text.contains(other),
                "{name}: {text}"
            );
        }
    }
}

/// The linker leaves the class of the older source in a PDB it goes on with:
/// three members then, four now. `open` and `total` are where they were,
/// `spare` has moved, and `s[1]` begins elsewhere.
#[test]
fn a_class_the_linker_left_in_the_pdb_is_not_taken_for_the_one_of_now() {
    let [read, next, local] = typed("again", &["again_read", "again_next", "again_local"])
        .try_into()
        .unwrap();
    assert!(reaches(&read, "open") && reaches(&read, "total"), "{read}");
    for text in [&read, &next] {
        assert!(!text.contains("s[1]"), "{text}");
        assert!(!reaches(text, "spare") && !reaches(text, "added"), "{text}");
    }
    assert!(
        !reaches(&next, "open") && !reaches(&next, "total"),
        "{next}"
    );
    assert!(
        local.contains("s.open") && local.contains("s.spare"),
        "{local}"
    );
}

/// Every definition is stored whole, under a name of its own. The bare name
/// says so, and that it has what they agree on: nothing was cut. No
/// reference that only has the name is of `enum E`; it is listed as well.
#[test]
fn a_name_of_several_definitions_lists_them() {
    let store = fixtures::Scratch::new("same-names-listed");
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .args(args)
            .arg("--store")
            .arg(&store.0)
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    let image = exports::fixture("same_names/p_o2.dll");
    let image = image.to_str().unwrap();
    let pdb = exports::fixture("same_names/p_o2.pdb");
    run(&["types-load", image, pdb.to_str().unwrap()]);
    for (name, has, lacks) in [
        ("S", "", "int id"),
        ("T", "int k;", "float part"),
        ("E", "FEW = 1", "MANY"),
    ] {
        let text = run(&["types", image, "--name", name]);
        let of = format!("2 different definitions, {name}#1 and {name}#2");
        assert!(text.contains(&of), "{name}: {text}");
        assert!(
            text.contains(has) && !text.contains(lacks),
            "{name}: {text}"
        );
        assert!(!text.contains("cut"), "{name}: {text}");
        for exact in ["#1", "#2"] {
            let text = run(&["types", image, "--name", &format!("{name}{exact}")]);
            assert!(!text.contains("different definitions"), "{text}");
            assert!(text.contains(&format!("{name}{exact} ")), "{text}");
        }
    }
}
