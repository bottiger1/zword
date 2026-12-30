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
        .join(format!(
            "{}_{level}.so",
            if level == "o3" {
                "chosen_variadic"
            } else {
                "chosen_callee"
            }
        ));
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
                    // What a register behind them is left with may follow as a
                    // remark.
                    let rest = shown.strip_prefix(list).unwrap_or_else(|| {
                        panic!("{level} {list}\n{text}");
                    });
                    assert!(
                        rest.starts_with(')')
                            || rest.starts_with(" /* rdx=0x")
                            || rest.starts_with(" /* rcx=0x"),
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

/// `f(c + 9, b)`: a division leaves something in RDX, which is no argument and
/// may stand in the remark alone.
#[test]
fn what_a_function_writes_is_no_argument() {
    for level in LEVELS {
        for (types, second) in [(false, "rsi"), (true, "b")] {
            let text = text(level, "chosen_division", types);
            let lists = lists(&text);
            assert_eq!(lists.len(), 1, "{level}\n{text}");
            let shown = lists[0].split("/*").next().unwrap().trim_end();
            assert_eq!(shown.matches(',').count(), 1, "{level}\n{text}");
            assert!(shown.contains(" + 9, "), "{level}\n{text}");
            assert!(shown.ends_with(second), "{level}\n{text}");
        }
    }
}

/// `f(c + 9)`: both functions take one argument. The registers behind it hold
/// what this function received, and the remark still names them.
#[test]
fn registers_received_do_not_become_arguments() {
    for level in LEVELS {
        for types in [false, true] {
            let text = text(level, "chosen_one", types);
            let lists = lists(&text);
            assert_eq!(lists.len(), 1, "{level}\n{text}");
            let (shown, remark) = lists[0].split_once(" /*").unwrap();
            assert!(shown.ends_with(" + 9"), "{level}\n{text}");
            assert!(!shown.contains(','), "{level}\n{text}");
            assert!(remark.starts_with(" rsi, rdx, rcx=0x"), "{level}\n{text}");
        }
    }
}

/// `f(*p, k)` with a structure on the stack: the text does not show it, so the
/// function is not complete.
#[test]
fn a_structure_on_the_stack_is_not_left_out_in_silence() {
    for level in LEVELS {
        for types in [false, true] {
            let text = text(level, "chosen_structure", types);
            assert!(
                text.contains("// partial: stack argument of a call is not rendered"),
                "{level}\n{text}"
            );
        }
    }
}

/// Seven arguments, one on the stack, all handed on: no list is claimed, `(?)`
/// stays.
#[test]
fn a_list_with_a_stack_argument_is_not_claimed() {
    for level in LEVELS {
        let text = text(level, "chosen_seven", false);
        assert_eq!(lists(&text), ["?) + 1;"], "{level}\n{text}");
        assert!(text.contains("a call shown with `(?)`"), "{level}\n{text}");
    }
}

/// `f(x, n)` with an `x` this function never touches: both functions read XMM0,
/// and the text does not show it, but says that a number may be missing. `n` is
/// in RDI; RSI holds nothing of the call.
#[test]
fn nothing_is_added_beside_a_number() {
    for level in LEVELS {
        for typed in [false, true] {
            let text = text(level, "chosen_number", typed);
            assert!(text.contains("// assumes:"), "{level}\n{text}");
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

/// `f(2, a + 5, b + 6)`, both functions variadic: their loop loads stack slots
/// for `va_arg`, and this call passes nothing there.
#[test]
fn a_variadic_function_does_not_say_what_is_on_the_stack() {
    for (types, list) in [(false, "2, rsi + 5, rdx + 6"), (true, "2, a + 5u, b + 6u")] {
        let text = text("o3", "chosen_variadic", types);
        assert!(!text.contains("// partial"), "{text}");
        assert!(!text.contains("not shown"), "{text}");
        assert!(
            lists(&text).iter().any(|shown| shown.starts_with(list)),
            "{text}"
        );
    }
}
