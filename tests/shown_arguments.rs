//! What a call passes is shown at the call, or the call says what is not.
//! The sources are in tests/fixtures/shown_arguments (shown.cpp, left.cpp), and what
//! each test expects is what they pass there.

use std::process::Command;

/// The readable text of `function` in the image `shown-LEVEL`.
fn text(image: &str, function: &str) -> String {
    image_text(&format!("shown-{image}"), function)
}

/// The readable text of `function` in `image`.
fn image_text(image: &str, function: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/shown_arguments/{image}",
        env!("CARGO_MANIFEST_DIR")
    );
    let name = format!("zword-shown-{}-{image}-{function}", std::process::id());
    let store = std::env::temp_dir().canonicalize().unwrap().join(name);
    let _ = std::fs::remove_dir_all(&store);
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(["decompile", &path, function, "--store"])
        .arg(&store)
        .args(["--no-pdb", "--text", "--readable"])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&store);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The variable `text` declares with the type `float` or `double`.
fn number<'a>(text: &'a str, ty: &str) -> &'a str {
    text.lines()
        .find_map(|line| line.trim().strip_prefix(ty)?.strip_prefix(' '))
        .and_then(|rest| rest.split([';', ' ']).next())
        .unwrap_or_else(|| panic!("no {ty}: {text}"))
}

/// The number is 1.0f, 2.5 or a loaded one on one path and what a call
/// returned on the other: the last call passes it in XMM1, and the argument
/// after it, whatever the call goes through.
#[test]
fn a_number_a_call_returned_on_one_path_is_passed_with_what_follows_it() {
    for image in ["o1.dll", "o2.dll"] {
        for (function, ty, open, close) in [
            ("merged_virtual", "float", "(rcx, r8, /*float*/ ", ", r9);"),
            ("merged_pointer", "float", "(rdx, /*float*/ ", ", r8);"),
            ("merged_tail", "float", "(rdx, /*float*/ ", ", ?)"),
            ("merged_wide", "double", "(rdx, /*double*/ ", ", r8);"),
            ("merged_loaded", "float", "(rdx, /*float*/ ", ", r8);"),
            ("merged_loop", "float", "(rdx, /*float*/ ", ", r8);"),
            ("merged_known", "float", "(rdx, /*float*/ ", ", r8);"),
        ] {
            let text = text(image, function);
            let body = text.split_once(") {\n").unwrap().1;
            let call = format!("{open}{}{close}", number(body, ty));
            assert!(body.contains(&call), "{image} {call} {text}");
            assert!(!text.contains("// partial"), "{image} {text}");
            assert!(!text.contains("not shown */"), "{image} {text}");
        }
        // Zero of either width: no type, but the register and its value.
        let text = text(image, "merged_zero_wide");
        assert!(text.contains("(rdx, /*xmm1*/ v1, r8);"), "{image} {text}");
        assert!(!text.contains("float "), "{image} {text}");
    }
}

/// `sink->lead(amount, from)`: the object is the first argument, the number
/// the second.
#[test]
fn a_number_in_the_second_position_is_passed_beside_the_object() {
    for image in ["o1.dll", "o2.dll"] {
        let text = text(image, "merged_first");
        assert!(text.contains("(rcx, /*float*/ v1, r8);"), "{image} {text}");
    }
}

/// A number that was only computed with stays out of the calls after it.
#[test]
fn a_number_used_before_the_call_is_no_argument() {
    for image in ["o1.dll", "o2.dll"] {
        for function in ["not_passed", "known_takes_none"] {
            let text = text(image, function);
            assert!(text.contains("(rdx, 4);"), "{image} {text}");
            assert!(!text.contains("not shown */"), "{image} {text}");
        }
    }
}

/// System V keeps the number in XMM0, where the first call left it on one
/// path. It is not shown, and the call that takes it says so.
#[test]
fn a_call_names_the_number_it_does_not_show() {
    for image in ["o1.so", "o2.so"] {
        for (function, arguments) in [
            ("merged_virtual", "(rdi, rdx, rcx, "),
            ("merged_pointer", "(rsi, rdx, "),
            ("merged_tail", "(rsi, rdx, "),
        ] {
            let text = text(image, function);
            let shown = format!("{arguments}/*float*/ ");
            let said = format!("{arguments}? /* xmm0 not shown */)");
            assert!(
                text.contains(&shown) || text.contains(&said),
                "{image} {text}"
            );
        }
    }
}

/// Nineteen calls that each store both stack arguments: every call shows its
/// own, and none of an earlier call's. A slot written by a 32-bit store that
/// nothing is seen to load may be a local variable: the call says that more
/// may follow instead.
#[test]
fn stack_arguments_are_shown_however_many_calls_come_before() {
    let lines = |image: &str, function: &str, callee: &str| {
        let text = text(image, function);
        let calls: Vec<String> = text
            .lines()
            .map(|line| line.trim().replace("/*?*/ ", ""))
            .filter(|line| line.trim_start_matches("return ").starts_with(callee))
            .collect();
        assert_eq!(calls.len(), 19, "{image} {text}");
        calls
    };
    let slots = (40..50).zip(50..60).chain((60..69).zip(70..79));
    for image in ["o1.dll", "o2.dll", "o1.so", "o2.so"] {
        let wide = lines(image, "many_wide", "forward_wide(");
        for (call, at) in wide.iter().zip(0..) {
            let shown = format!(", 1, 2, 3, {:#x}, {:#x}", 40 + at, 60 + at);
            assert!(call.contains(&shown), "{image} {call}");
        }
        for (call, (fifth, sixth)) in lines(image, "many_forwards", "forward(")
            .iter()
            .zip(slots.clone())
        {
            let shown = format!(", 1, 2, 3, {fifth:#x}, {sixth:#x}");
            let open = call.contains(", 1, 2, 3, ? /* stack argument not shown */);")
                || call.contains(", 1, 2, 3, ?);");
            assert!(open || call.contains(&shown), "{image} {call}");
        }
    }
}

/// hand_on(to, s->count) beside a local variable in the first slot past the
/// home space: the slot is no argument for its place, and makes none of the
/// registers before it one, of the call or of the function itself.
#[test]
fn a_local_variable_in_the_argument_area_makes_no_argument() {
    for image in ["o1.dll", "o2.dll"] {
        for function in ["narrow_local", "wide_local"] {
            let text = text(image, function);
            let line = |wanted: &str| {
                text.lines()
                    .find(|line| line.contains(wanted) && !line.starts_with("//"))
                    .unwrap_or_else(|| panic!("{image} {text}"))
            };
            let head = line(&format!(" {function}("));
            assert!(
                !head.contains("r8") && !head.contains("r9"),
                "{image} {head}"
            );
            let call = line("hand_on(");
            // `? /* r9? */` names what may follow.
            let listed = call.split(", ?").next().unwrap();
            assert!(
                !listed.contains("r9") && !listed.contains(", 0"),
                "{image} {call}"
            );
            // Whether the slot is an argument the machine code leaves open.
            assert!(call.contains(", ?"), "{image} {call}");
        }
    }
}

/// Status and readable text, without its comment lines, of `function` in
/// `slots-LEVEL.dll`, with the PDB loaded where `typed`.
fn slots(level: &str, function: &str, typed: bool) -> (String, String) {
    let directory = format!(
        "{}/tests/fixtures/shown_arguments",
        env!("CARGO_MANIFEST_DIR")
    );
    let dll = format!("{directory}/slots-{level}.dll");
    let name = format!(
        "zword-slots-{}-{level}-{function}-{typed}",
        std::process::id()
    );
    let store = std::env::temp_dir().canonicalize().unwrap().join(name);
    let _ = std::fs::remove_dir_all(&store);
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .args(args)
            .arg("--store")
            .arg(&store)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{error}");
        String::from_utf8(output.stdout).unwrap()
    };
    if typed {
        run(&[
            "types-load",
            &dll,
            &format!("{directory}/slots-{level}.pdb"),
        ]);
    }
    let shown = run(&[
        "decompile",
        &dll,
        function,
        "--no-pdb",
        "--text",
        "--readable",
    ]);
    let _ = std::fs::remove_dir_all(&store);
    let partial = shown.lines().any(|line| line.starts_with("// partial: "));
    let status = if partial { "partial" } else { "complete" };
    let lines = shown.lines().filter(|line| !line.starts_with("//"));
    (status.to_owned(), lines.collect::<Vec<_>>().join("\n"))
}

/// Calls with five and six arguments, where the registers after the first
/// still hold what the function received. A slot written whole is in the
/// list. A narrower one is not, and the function is partial for it: the value
/// was stored for the call, so that no received argument explains the `?`.
#[test]
fn a_stored_argument_is_shown_or_the_function_is_partial() {
    for level in ["o1", "o2"] {
        for (typed, first, rest) in [
            (false, "(*rcx, ", "/*?*/ rdx, /*?*/ r8, /*?*/ r9, "),
            (true, "(t->name, ", "/*?*/ a, /*?*/ b, /*?*/ c, "),
        ] {
            for function in ["wide_fifth", "wide_received", "wide_repeated"] {
                let (status, text) = slots(level, function, typed);
                let list = format!("hand_wide{first}{rest}");
                assert!(text.contains(&list), "{level} {text}");
                assert_eq!(status, "complete", "{level} {text}");
            }
            let (_, text) = slots(level, "wide_fifth", typed);
            assert!(text.contains(&format!("{rest}7);")), "{level} {text}");
            for function in ["narrow_fifth", "narrow_received", "narrow_sixth"] {
                let (status, text) = slots(level, function, typed);
                assert_eq!(status, "partial", "{level} {text}");
                assert!(text.contains(&format!("{first}? /* ")), "{level} {text}");
                assert!(text.contains("stack argument not shown */"), "{text}");
            }
        }
    }
}

/// Nineteen calls with six arguments each: every call shows its own, and one
/// that says there may be more, to a callee that reads such a slot itself,
/// leaves the function partial.
#[test]
fn a_list_that_may_be_short_is_no_complete_text() {
    for level in ["o1", "o2"] {
        for typed in [false, true] {
            let (status, text) = slots(level, "many_read", typed);
            let calls: Vec<String> = text
                .lines()
                .filter(|line| line.contains("hand_read("))
                .map(|line| line.replace("/*?*/ ", ""))
                .collect();
            assert_eq!(calls.len(), 19, "{level} {text}");
            for (at, call) in calls.iter().enumerate() {
                let shown = format!(", 1, 2, 3, {:#x}, {:#x}", 40 + at, 60 + at);
                assert!(call.contains(&shown), "{level} {call}");
            }
            let open = calls.iter().any(|call| call.contains(", ?"));
            assert!(!open || status == "partial", "{level} {status} {text}");
        }
    }
}

/// The slot is the first element of a local array: the callee's prototype has
/// fewer parameters, so neither the slot nor a register is one, of the call or
/// of the function itself.
#[test]
fn a_prototype_settles_what_a_local_array_beside_the_call_is() {
    for level in ["o1", "o2"] {
        for (function, head, call) in [
            ("local_first", "struct Item *t", "hand_one(/*?*/ t);"),
            ("local_loaded", "struct Item *t", "hand_one(t->name);"),
            (
                "local_after_work",
                "struct Item *t, int k, int m, int w",
                "hand_one(t->name);",
            ),
            (
                "local_made_third",
                "struct Item *t",
                "hand_three(t->name, t->size, 0);",
            ),
            ("local_handed_three", "", "/*?*/ n, /*?*/ k);"),
            ("local_narrow", "struct Item *t, int i", "hand_one("),
            ("local_wide", "struct Item *t, int i", "hand_one("),
        ] {
            let (_, text) = slots(level, function, true);
            let head = format!(" {function}({head}");
            assert!(text.contains(&head), "{level} {text}");
            let line = text.lines().find(|line| line.contains("hand_")).unwrap();
            assert!(line.contains(call), "{level} {text}");
            assert!(!line.contains("r9"), "{level} {text}");
            assert!(
                !text.contains(", 0);") || function == "local_made_third",
                "{text}"
            );
        }
    }
}

/// `hand_on(to, 4)` after other work left its values in the next registers:
/// the callee only passes them to a function not known, so the text cannot
/// tell, and says so. An argument made for the call alone is not in doubt.
#[test]
fn what_a_callee_only_hands_on_is_in_doubt_where_other_work_left_it() {
    for (image, call) in [
        ("o1.dll", "hand_on(rdx, 4, /*?*/ v2, /*?*/ v1)"),
        ("o2.dll", "hand_on(rdx, 4, /*?*/ v2, /*?*/ v1)"),
        ("o2.so", "hand_on(rsi, 4, /*?*/ &sum /* 0x"),
    ] {
        let text = text(image, "spare_after");
        assert!(text.contains(call), "{image} {text}");
    }
    for image in ["o1.dll", "o2.dll", "o1.so", "o2.so"] {
        let text = text(image, "three_made");
        let call = text
            .lines()
            .find(|line| line.contains("hand_on_three(") && !line.starts_with("//"));
        let call = call.unwrap_or_else(|| panic!("{image} {text}"));
        // The third is no guess; what is behind it may be left over.
        let sure = call.split("/*?*/").next().unwrap();
        assert!(sure.contains(", 4, r"), "{image} {call}");
        assert!(
            sure.trim_end_matches(", ").matches(", ").count() == 2,
            "{image} {call}"
        );
    }
}

/// A value set before a call that neither takes nor writes its register
/// waits for the next one; what the call before was given is left over.
#[test]
fn a_value_kept_over_a_call_that_passes_it_by_is_no_left_over_one() {
    for image in ["o1.dll", "o2.dll", "o1.so", "o2.so"] {
        let line = |function: &str, callee: &str| {
            text(image, function)
                .lines()
                .find(|line| line.contains(callee) && !line.starts_with("//"))
                .unwrap_or_else(|| panic!("{image} {function}"))
                .to_owned()
        };
        // hand_on_three(to, 4, 16): g++ -O2 sets both numbers before tick().
        let call = line("made_before_tick", "hand_on_three(");
        assert!(call.contains(", 4, 0x10"), "{image} {call}");
        // weigh(to, 5, to + 3); hand_on(to, 4)
        let call = line("left_by_weigh", " hand_on(");
        let sure = call.split("/*?*/").next().unwrap();
        let sure = sure.trim_end_matches([' ', ',', ')', ';']);
        assert!(sure.ends_with(", 4"), "{image} {call}");
    }
}

/// The clause for a call whose next XMM register holds a number of the
/// function's.
const NUMBER_LEFT: &str =
    "may also take a number this function works with and leaves in an XMM register";

/// `total = t * 2; passed(*p, total);` and the same with `one(*p)` are the
/// same code: whether the number is an argument is open, and each text says so,
/// in the list or above the function. What is no number, and what the callee's
/// own code settles, is not said.
#[test]
fn a_number_left_in_its_register_may_be_an_argument_and_the_text_says_so() {
    for image in ["left-o1.dll", "left-o2.dll", "left-o1.so", "left-o2.so"] {
        for function in [
            "stored_and_passed",
            "stored_alone",
            "read_and_passed",
            "stored_and_passed_last",
        ] {
            let text = image_text(image, function);
            let call = text
                .lines()
                .find(|line| {
                    line.contains(")(") && line.ends_with(";") || line.contains("tail call")
                })
                .unwrap_or_else(|| panic!("{image} {text}"));
            assert!(
                text.contains(NUMBER_LEFT) || call.contains("xmm") || call.contains(", ?)"),
                "{image} {function} {text}"
            );
        }
        for function in [
            "zero_stored",
            "block_copied",
            "passed_alone",
            "stored_before_a_known_one",
        ] {
            let text = image_text(image, function);
            assert!(!text.contains(NUMBER_LEFT), "{image} {function} {text}");
        }
    }
    // Here nothing but the clause says it.
    for image in ["left-o1.dll", "left-o2.dll"] {
        for function in ["stored_and_passed", "stored_alone", "read_and_passed"] {
            let text = image_text(image, function);
            assert!(text.contains(NUMBER_LEFT), "{image} {function} {text}");
        }
    }
}

/// Eight arguments beside an array of the caller's that an index reaches,
/// through a pointer and to a function that only jumps on through it: the list
/// ends at the registers and says that it may go on.
#[test]
fn a_stack_argument_an_index_may_reach_is_not_left_out_in_silence() {
    for image in ["left-o1.dll", "left-o2.dll", "left-o1.so", "left-o2.so"] {
        for function in ["beside_an_array", "beside_an_array_and_on"] {
            let text = image_text(image, function);
            let call = (text.lines())
                .find(|line| {
                    ["rdx, rdx, rdx", "rsi, rsi, rsi"]
                        .iter()
                        .any(|list| line.contains(list))
                })
                .unwrap_or_else(|| panic!("{image} {text}"));
            assert!(call.contains(", ?"), "{image} {function} {text}");
        }
    }
}
