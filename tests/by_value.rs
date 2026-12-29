//! A call that passes a structure by value on the stack (System V), on
//! `tests/fixtures/by_value`: C++ built by g++ at -O1, -O2 and -Os. Each caller
//! writes the structure below the call, as the convention has it; the text
//! shows it, or the function is partial. The expected results are the
//! source's.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const LEVELS: [&str; 3] = ["o1", "o2", "os"];

/// The readable text of `function`, with the types of the DWARF or without.
fn text(level: &str, function: &str, typed: bool) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let image: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/by_value")
        .join(format!("by_value_{level}.so"));
    let store = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "zword-by-value-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let run = |arguments: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .args(&arguments[..1])
            .arg(&image)
            .args(&arguments[1..])
            .arg("--store")
            .arg(&store)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{level} {function}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    if typed {
        run(&["types-load"]);
    }
    let text = run(&["decompile", function, "--text", "--readable"]);
    let _ = std::fs::remove_dir_all(&store);
    text
}

const PARTIAL: &str = "// partial: stack argument of a call is not rendered";

/// However the callee takes the structure, the caller does not pass for
/// complete without it.
#[test]
fn a_structure_the_text_leaves_out_is_said() {
    for level in LEVELS {
        for typed in [false, true] {
            for function in [
                "pass_loop",
                "pass_index",
                "pass_real",
                "pass_handed",
                "pass_copied",
                "pass_alone",
            ] {
                let text = text(level, function, typed);
                assert!(text.contains(PARTIAL), "{level} {typed}\n{text}");
            }
        }
    }
}

/// Behind six integers the slots are listed: four words of the structure.
#[test]
fn a_structure_behind_six_integers_is_listed() {
    for level in LEVELS {
        let text = text(level, "pass_behind", false);
        assert!(!text.contains("partial"), "{level}\n{text}");
        let list = text
            .split_once("(rdi, rsi, rdx, rcx, r8, r9, ")
            .and_then(|(_, rest)| rest.split_once(") + 1"))
            .unwrap_or_else(|| panic!("{level}\n{text}"))
            .0;
        assert_eq!(list.split(", ").count(), 4, "{level}\n{text}");
        for (word, member) in ["field_0", "field_8", "field_10", "field_18"]
            .into_iter()
            .enumerate()
        {
            let shown = list.split(", ").nth(word).unwrap();
            // The word itself, or a variable loaded from it before.
            let loaded = shown
                .trim_start_matches("/*?*/ ")
                .split(' ')
                .next()
                .unwrap();
            assert!(
                shown.ends_with(member)
                    || text.lines().any(|line| {
                        line.contains(&format!("{loaded} = ")) && line.contains(member)
                    }),
                "{level} {word}\n{text}"
            );
        }
    }
}

/// An array of the callee's own frame, one it aligns its stack pointer for,
/// and the `va_list` of a variadic callee take nothing the caller left out.
#[test]
fn a_callee_with_an_array_of_its_own_takes_none() {
    for level in LEVELS {
        for typed in [false, true] {
            for function in [
                "none_own",
                "none_aligned",
                "none_variable",
                "none_variable_behind",
            ] {
                let text = text(level, function, typed);
                assert!(!text.contains("// partial"), "{level} {typed}\n{text}");
            }
        }
    }
}
