//! Values an `if` and its `else` choose between, on
//! `tests/fixtures/chosen_values`: C++ built by MSVC (/O1, /O2) and g++ (-O1
//! to -O3), its source beside it. Each function named here jumps to one of two
//! places that give the variable a value (`objdump -d`), as the source does.

use std::path::Path;
use std::process::Command;

fn readable(file: &str, function: &str) -> String {
    let image = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/chosen_values")
        .join(file);
    let store = (std::env::temp_dir().canonicalize().unwrap()).join(format!(
        "zword-chosen-values-{}-{file}-{function}",
        std::process::id()
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .arg("decompile")
        .arg(&image)
        .args([function, "--text", "--readable", "--no-pdb", "--store"])
        .arg(&store)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&store);
    assert!(
        output.status.success(),
        "{file} {function}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

const ALL: [&str; 5] = [
    "values_o1.dll",
    "values_o2.dll",
    "values_o1.so",
    "values_o2.so",
    "values_o3.so",
];

/// The one line of `text` that chooses, without its indentation.
fn choice(text: &str) -> &str {
    let mut found = text.lines().filter(|line| line.contains(" ? "));
    let line = found.next().unwrap_or_else(|| panic!("{text}"));
    assert!(found.next().is_none() && !text.contains("else"), "{text}");
    line.trim_start()
}

#[test]
fn a_value_chosen_from_two_is_one_line() {
    for file in ALL {
        let text = readable(file, "next_of");
        let line = choice(&text);
        assert!(line.starts_with("uint64_t v1 = r"), "{file}: {text}");
        let text = readable(file, "speed_of");
        let line = choice(&text);
        let (condition, arms) = line.split_once(" ? ").unwrap();
        assert!(condition.starts_with("float v1 = r"), "{file}: {text}");
        // The member where the pointer is there.
        let there = condition.ends_with(" != 0");
        let (first, second) = arms.trim_end_matches(';').split_once(" : ").unwrap();
        let (member, other) = if there {
            (first, second)
        } else {
            (second, first)
        };
        assert!(member.ends_with("[6]") && other == "1.5f", "{file}: {text}");
    }
    for file in ["values_o1.dll", "values_o1.so"] {
        let text = readable(file, "index_of");
        let line = choice(&text);
        assert!(line.starts_with("uint32_t v1 = r"), "{file}: {text}");
    }
    // Declared in the loop, whose other variables keep their place.
    for file in ["values_o1.dll", "values_o2.dll", "values_o1.so"] {
        let text = readable(file, "sum");
        let line = choice(&text);
        assert!(line.starts_with("uint32_t v"), "{file}: {text}");
        assert!(text.contains("    uint32_t i;\n"), "{file}: {text}");
    }
}

#[test]
fn a_signed_and_an_unsigned_value_stay_apart_before_a_wider_one() {
    // `result` gets the sign of `give`'s value and none of `give_unsigned`'s:
    // `?:` would make both unsigned first.
    for file in ALL {
        let text = readable(file, "wider");
        assert!(
            text.contains("} else {") && !text.contains(" ? "),
            "{file}: {text}"
        );
        assert!(text.contains(" = (int32_t)"), "{file}: {text}");
    }
}
