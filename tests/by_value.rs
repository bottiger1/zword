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
    text_of("by_value", level, function, typed)
}

fn text_of(source: &str, level: &str, function: &str, typed: bool) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let image: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/by_value")
        .join(format!("{source}_{level}.so"));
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

const LOADED: &str = "// partial: stack argument of a call is not rendered";
const BY_ADDRESS: &str = "// partial: how many stack arguments a call takes is not known";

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
                assert!(
                    text.contains(LOADED) || text.contains(BY_ADDRESS),
                    "{level} {typed}\n{text}"
                );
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

/// The arguments of the call of `callee` in the body of `text`, but for the
/// mark of a doubtful one and the casts to the width the function has it in.
fn list(text: &str, callee: &str) -> Vec<String> {
    let body = text.split_once("{\n").unwrap().1;
    let after = body.split_once(&format!("{callee}(")).unwrap().1;
    let mut depth = 0;
    let end = after.find(|c| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        depth < 0
    });
    let plain = after[..end.unwrap()]
        .replace("/*?*/ ", "")
        .replace("(uint64_t)", "");
    plain.split(", ").map(str::to_owned).collect()
}

/// A callee that also takes the address of the one stack parameter it loads
/// has seven parameters, and the jump to it hands over all of them.
#[test]
fn a_jump_that_shows_the_slot_is_complete() {
    // g++ -O1 makes a call of it.
    for level in ["o2", "os"] {
        for (typed, shown) in [
            (false, "rsi, rdi, rdx, rcx, r8, r9, stack_8"),
            (true, "b, a, c, d, e, f, g"),
        ] {
            let text = text_of("one_slot", level, "jump_seven", typed);
            assert_eq!(list(&text, "seven").join(", "), shown, "{level}\n{text}");
            assert!(!text.contains("// partial"), "{level} {typed}\n{text}");
        }
    }
}

/// g++ -Os aligns the stack by a push of some register. With types the list has
/// the seven arguments of the prototype; without, the word pushed is only
/// possible, and the text says that the number is not known.
#[test]
fn a_push_that_aligns_the_stack_is_no_argument() {
    for level in LEVELS {
        let typed = text_of("one_slot", level, "call_seven", true);
        assert_eq!(
            list(&typed, "seven").join(", "),
            "b, a, 1, 2, 3, 4, b + 1",
            "{level}\n{typed}"
        );
        assert!(!typed.contains("// partial"), "{level}\n{typed}");
        let untyped = text_of("one_slot", level, "call_seven", false);
        let shown = list(&untyped, "seven");
        assert_eq!(
            shown[..7].join(", "),
            "rsi, rdi, 1, 2, 3, 4, rsi + 1",
            "{level}\n{untyped}"
        );
        if shown.len() > 7 {
            assert_eq!(level, "os", "{untyped}");
            assert_eq!(shown.len(), 9, "{untyped}");
            assert_eq!(shown[8], "?", "{untyped}");
            assert!(
                untyped.contains(&format!(", /*?*/ {}, ?)", shown[7])),
                "{untyped}"
            );
            assert!(untyped.contains(BY_ADDRESS), "{untyped}");
        }
    }
}

/// The callee never reads its eighth argument, and only the prototype says that
/// there is one: with it the call is whole. Without it the word stays in the
/// list, and where it may be the push that aligns the stack the text says so.
#[test]
fn an_argument_the_callee_does_not_read_stays() {
    for level in LEVELS {
        for (typed, all) in [
            (true, "b, a, 1, 2, 3, 4, g, a"),
            (false, "rsi, rdi, 1, 2, 3, 4, rdx, rdi"),
        ] {
            let text = text_of("one_slot", level, "call_ignores_last", typed);
            let mut shown = list(&text, "ignores_last");
            assert_eq!(
                text.contains("// partial"),
                shown.last().unwrap() == "?",
                "{level}\n{text}"
            );
            if shown.last().unwrap() == "?" {
                assert!(!typed && text.contains(BY_ADDRESS), "{level}\n{text}");
                shown.pop();
                if shown.len() == 9 {
                    // `push rax` aligns the stack for the eight.
                    assert_eq!((level, shown[8].as_str()), ("os", "rax"), "{text}");
                    assert!(text.contains(", /*?*/ rax, ?)"), "{text}");
                    shown.pop();
                }
            }
            assert_eq!(shown.join(", "), all, "{level}\n{text}");
        }
    }
}

/// The eighth parameter is only handed on by its address: the text shows it or
/// is partial.
#[test]
fn an_argument_taken_only_by_its_address_is_shown_or_said() {
    for level in LEVELS {
        for (typed, all) in [
            (false, "rsi, rdi, 1, 2, 3, 4, rsi + 1, rdx"),
            (true, "b, a, 1, 2, 3, 4, b + 1, c"),
        ] {
            let text = text_of("one_slot", level, "call_eight", typed);
            assert!(
                list(&text, "eight").join(", ") == all || text.contains(BY_ADDRESS),
                "{level} {typed}\n{text}"
            );
        }
    }
}

/// A function that finds its caller's frame again through a register, with
/// arrays of its own only.
#[test]
fn a_callee_that_aligns_its_stack_takes_none() {
    for level in LEVELS {
        for typed in [false, true] {
            let text = text_of("one_slot", level, "none_aligned_and_variable", typed);
            assert_eq!(list(&text, "aligned_and_variable").len(), 2, "{text}");
            assert!(!text.contains("// partial"), "{level} {typed}\n{text}");
        }
    }
}

/// A caller reads the second part of the structure, which the function leaves
/// in XMM1 as it received it: the text of the number in XMM0 says that it
/// shows that one alone. Nothing of the kind stands at a plain number.
#[test]
fn a_second_part_only_a_caller_shows_is_said() {
    for level in ["o1", "o2"] {
        let pair = text_of("second_part", level, "loop_sum", false);
        assert!(pair.contains("double loop_sum("), "{level}\n{pair}");
        assert!(
            pair.contains("the result is XMM0 alone: XMM1 may hold a second one"),
            "{level}\n{pair}"
        );
        let plain = text_of("second_part", level, "plain_sum", false);
        assert!(plain.contains("double plain_sum("), "{level}\n{plain}");
        assert!(!plain.contains("XMM1"), "{level}\n{plain}");
    }
}
