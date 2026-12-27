//! What a call passes is shown at the call, or the call says what is not.
//! The sources are in tests/fixtures/shown_arguments/shown.cpp, and what
//! each test expects is what they pass there.

use std::process::Command;

/// The readable text of `function` in the image `shown-LEVEL`.
fn text(image: &str, function: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/shown_arguments/shown-{image}",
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
/// own, and none of an earlier call's.
#[test]
fn stack_arguments_are_shown_however_many_calls_come_before() {
    let slots = (40..50).zip(50..60).chain((60..69).zip(70..79));
    for image in ["o1.dll", "o2.dll", "o1.so", "o2.so"] {
        let text = text(image, "many_forwards");
        let calls: Vec<&str> = text
            .lines()
            .filter(|line| line.trim_start().starts_with("forward("))
            .collect();
        assert_eq!(calls.len(), 19, "{image} {text}");
        for (call, (fifth, sixth)) in calls.iter().zip(slots.clone()) {
            let call = call.replace("/*?*/ ", "").replace("/*low 32*/ ", "");
            let shown = format!(", 1, 2, 3, {fifth:#x}, {sixth:#x}");
            assert!(call.contains(&shown), "{image} {call}");
        }
        assert!(!text.contains("is not rendered"), "{image} {text}");
        assert!(!text.contains("not shown */"), "{image} {text}");
    }
}

/// An array indexed by a computed value does not take the stack arguments
/// from a call through a virtual table: the source passes eight.
#[test]
fn a_call_keeps_its_stack_arguments_beside_an_indexed_array() {
    for image in ["o1.dll", "o2.dll"] {
        let text = text(image, "indexed_frame");
        let call = text
            .lines()
            .find(|line| line.contains("(rcx, frame.arr_48, "))
            .unwrap_or_else(|| panic!("{image} {text}"));
        let shown = ", &frame.obj_58, /*?*/ r8, /*?*/ ";
        assert!(call.contains(shown), "{image} {call}");
        assert!(
            call.contains(", /*?*/ 0x123456789, /*?*/ /*low 32*/ "),
            "{image} {call}"
        );
        assert_eq!(call.matches("/*?*/").count(), 4, "{image} {call}");
        assert!(!text.contains("// partial"), "{image} {text}");
    }
}

/// The same for a function that only hands its stack arguments on, a jump
/// through a pointer. The source passes the `int` `buffer[at ^ 1]` fifth; the
/// unknown code may read its slot wider, and the sixth, so the list stays open.
#[test]
fn a_callee_that_hands_its_stack_arguments_on_keeps_them_too() {
    for image in ["o1.dll", "o2.dll"] {
        let text = text(image, "indexed_forward");
        assert!(
            text.contains(" forward(1, 2, 3, 4, /*?*/ /*low 32*/ v"),
            "{image} {text}"
        );
        assert!(text.contains(", ?);"), "{image} {text}");
    }
}

/// Read from `buffer[i - 1]` on, the array may begin in the slot of the sixth
/// argument: the list says that one more may follow.
#[test]
fn a_slot_an_array_may_begin_in_leaves_the_list_open() {
    for image in ["o1.dll", "o2.dll"] {
        let text = text(image, "indexed_below");
        assert!(
            text.contains("(v2, 1, 2, 3, /*?*/ /*low 32*/ v3, ?);"),
            "{image} {text}"
        );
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
