//! A call through a pointer that one of two known functions is put into, on
//! `tests/fixtures/chosen_callee`: C++ built by g++ at -O1, -O2 and -Os. The
//! pointer has one type, so what one of the two functions reads is an argument
//! of the call. The expected lists are the source's.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const LEVELS: [&str; 3] = ["o1", "o2", "os"];

/// The readable text of `function`, with the types of the DWARF or without.
fn text(level: &str, function: &str, typed: bool) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let image: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/chosen_callee")
        .join(format!("chosen_callee_{level}.so"));
    let store = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "zword-chosen-callee-{}-{}",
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

/// The calls through a pointer in `text`: what follows `)(`, to the end of the
/// line.
fn lists(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| line.starts_with(' ') && line.contains("(*"))
        .map(|line| line.rsplit_once(")(").unwrap().1)
        .collect()
}

#[test]
fn a_call_takes_what_either_function_reads() {
    for level in LEVELS {
        for (function, untyped, typed) in [
            ("chosen_member", "rdi, rsi", "c, k"),
            ("chosen_three", "rdi, rsi, rdx", "a, b, c"),
            // Only one of the two uses its second argument.
            ("chosen_ignored", "rdi, rsi", "a, b"),
        ] {
            for (types, list) in [(false, untyped), (true, typed)] {
                let text = text(level, function, types);
                assert!(!text.contains("// partial"), "{level}\n{text}");
                let lists = lists(&text);
                assert!(!lists.is_empty(), "{level}\n{text}");
                for shown in lists {
                    // What is left in RDX, where one of the two writes it,
                    // may stand behind them as a remark.
                    let rest = shown.strip_prefix(list).unwrap_or_else(|| {
                        panic!("{level} {list}\n{text}");
                    });
                    assert!(
                        rest.starts_with(')') || rest.starts_with(" /* rdx=0x"),
                        "{level} {list}\n{text}"
                    );
                }
            }
        }
    }
}

/// The function is chosen by a branch that also stores: `f(*p, a, b)`.
#[test]
fn a_function_chosen_by_a_branch_takes_them_too() {
    for level in LEVELS {
        for (types, rest) in [(false, ", rsi, rdx);"), (true, ", a, b);")] {
            let text = text(level, "chosen_late", types);
            let lists = lists(&text);
            assert!(!lists.is_empty(), "{level}\n{text}");
            for shown in lists {
                assert!(shown.ends_with(rest), "{level}\n{text}");
                assert_eq!(shown.matches(',').count(), 2, "{level}\n{text}");
            }
        }
    }
}

/// The seventh argument is the one this function received on the stack.
#[test]
fn a_stack_argument_of_either_function_is_listed() {
    for level in LEVELS {
        let text = text(level, "chosen_seven", false);
        let lists = lists(&text);
        assert_eq!(lists.len(), 1, "{level}\n{text}");
        let rest = lists[0]
            .strip_prefix("rdi, rsi, rdx, rcx, r8, r9, ")
            .unwrap_or_else(|| panic!("{level}\n{text}"));
        let seventh = rest.split(')').next().unwrap();
        assert!(
            seventh == "stack_8" || text.contains(&format!("{seventh} = stack_8;")),
            "{level}\n{text}"
        );
    }
}

/// `f(x, n)` with an `x` this function never touches: both functions read XMM0,
/// and the text cannot show it. `n` is in RDI; RSI holds nothing of the call.
#[test]
fn a_number_either_function_reads_is_not_left_out_in_silence() {
    for level in LEVELS {
        for typed in [false, true] {
            let text = text(level, "chosen_number", typed);
            assert!(text.contains("// partial"), "{level}\n{text}");
            for shown in lists(&text) {
                assert!(!shown.starts_with("rdi, rsi"), "{level}\n{text}");
                assert!(!shown.starts_with("n, rsi"), "{level}\n{text}");
            }
        }
    }
}

/// Nothing is known of a function this one received, so nothing is proven of
/// the pointer: the fourth register keeps its mark.
#[test]
fn a_function_received_proves_nothing() {
    for level in LEVELS {
        let text = text(level, "chosen_or_given", false);
        let lists = lists(&text);
        assert_eq!(lists.len(), 1, "{level}\n{text}");
        assert!(
            lists[0].starts_with("rsi, rdx, rcx /* rcx=0x"),
            "{level}\n{text}"
        );
    }
}
