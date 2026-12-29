//! Numbers in XMM registers that no text of the call itself shows: received
//! by the function and handed on, or written for a callee that ignores them.
//! What each call passes is in tests/fixtures/received_numbers/passed.cpp.

use std::process::Command;

fn text(function: &str, loaded: bool, readable: bool) -> String {
    let name = format!(
        "zword-received-{}-{function}-{loaded}-{readable}",
        std::process::id()
    );
    let folder = std::env::temp_dir().canonicalize().unwrap().join(name);
    let _ = std::fs::remove_dir_all(&folder);
    let store = folder.to_str().unwrap();
    let base = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/received_numbers/passed"
    );
    let (image, pdb) = (format!("{base}.dll"), format!("{base}.pdb"));
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    if loaded {
        run(&["types-load", &image, &pdb, "--store", store]);
    }
    let mut args = vec![
        "decompile",
        &image,
        function,
        "--store",
        store,
        "--no-pdb",
        "--text",
    ];
    if readable {
        args.push("--readable");
    }
    let text = run(&args);
    let _ = std::fs::remove_dir_all(&folder);
    text
}

/// `function` of the image by_value_gcc.so with its own debug information.
fn by_value(function: &str, readable: bool) -> String {
    let image = format!(
        "{}/tests/fixtures/received_numbers/by_value_gcc.so",
        env!("CARGO_MANIFEST_DIR")
    );
    let folder = std::env::temp_dir().join(format!(
        "zword-by-value-{}-{function}-{readable}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&folder);
    let store = folder.to_str().unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    run(&["types-load", &image, "--store", store]);
    let mut args = vec!["decompile", &image, function, "--store", store, "--text"];
    if readable {
        args.push("--readable");
    }
    let text = run(&args);
    let _ = std::fs::remove_dir_all(&folder);
    text
}

/// The function has `to` in XMM2 and the callee's third parameter is a
/// number, in XMM2: it is passed, though no instruction writes it.
#[test]
fn a_received_number_behind_a_written_argument_is_passed() {
    for readable in [false, true] {
        for (function, call) in [
            ("turned", "->turn(d, /*xmm1*/ 0, to"),
            ("turned_last", "->turn(d, /*xmm1*/ 0, to"),
            ("turned_by_one", "->turn(d, /*float*/ 1.0f"),
            ("moved", "->move(d, 3, to)"),
            ("both", "->turn(d, from, to"),
            ("told", "->told(d, /*float*/ 2.0f"),
            ("paired", "->pair(d, 4, two)"),
        ] {
            let text = text(function, true, readable);
            let line = text
                .lines()
                .find(|line| line.contains(call))
                .unwrap_or_else(|| panic!("{function} {readable}\n{text}"));
            assert!(
                line.contains(", to)")
                    || line.contains(", /*?*/ to)")
                    || line.contains(", to, ?)")
                    || line.contains(", two)"),
                "{function} {readable}\n{text}"
            );
            assert!(!line.contains("the call shows"), "{text}");
        }
    }
}

/// A number received that the callee has no parameter for is no argument.
#[test]
fn a_received_number_past_the_parameters_is_not_passed() {
    for function in ["stepped", "stepped_only"] {
        let text = text(function, true, true);
        assert!(text.contains("->step(d, 5)"), "{text}");
    }
}

/// Where the third argument is not known the text says that it is missing.
#[test]
fn a_missing_argument_of_a_virtual_call_is_noted() {
    for readable in [false, true] {
        let text = text("fewer", true, readable);
        assert!(
            text.contains("/* the prototype has 3 parameters; the call shows 2 */"),
            "{text}"
        );
    }
}

/// `movaps xmm3, xmm2` before a call whose callee ignores its fourth
/// parameter: nothing else reads XMM3, so the call passes it. A number an
/// instruction converted is not one.
#[test]
fn a_number_written_for_a_callee_that_ignores_it_is_shown() {
    let shown = text("computed", true, true);
    assert!(
        shown.contains("ignores(d, (way * 3u) + d->used, way ^ 5, /*?*/ /*float*/ to + to)"),
        "{shown}"
    );
    let untyped = text("computed", false, false);
    assert!(
        untyped.contains("/*?*/ /*float*/ xmm2 + xmm2)"),
        "{untyped}"
    );
    let converted = text("converted", false, false);
    let line = converted
        .lines()
        .find(|line| line.contains("sub_1800"))
        .unwrap_or_else(|| panic!("{converted}"));
    assert!(!line.contains("/*?*/"), "{converted}");
}

/// The callee ignores both of its numbers. Where the text shows fewer than
/// the prototype has it says so, whatever it shows of the others, and no
/// register a parameter carries is said to be carried by none.
#[test]
fn a_number_missing_beside_one_that_is_shown_is_noted() {
    for readable in [false, true] {
        for (function, shown) in [
            // The readable view adds `to`, in the register it was received in.
            ("ignored_after", 2 + usize::from(readable)),
            ("ignored_loaded", 2 + usize::from(readable)),
            ("ignored_swapped", 3),
            ("ignored_moved", 3),
            ("ignored_last", 3),
            ("ignored_constants", 3),
        ] {
            let text = text(function, true, readable);
            let line = text
                .lines()
                .find(|line| line.contains("ignores_both(d"))
                .unwrap_or_else(|| panic!("{function} {readable}\n{text}"));
            let noted = line.contains("/* the prototype has 3 parameters; the call shows ");
            // A line that shows all three needs no note.
            let list = line.split_once("ignores_both(").unwrap().1;
            let list = list.split(" /* the prototype").next().unwrap();
            let listed = 1 + list.matches(", ").count();
            assert_eq!(noted, listed < 3, "{function} {readable}\n{text}");
            assert!(listed <= shown, "{function} {readable}\n{text}");
            assert!(
                !text.contains("// partial"),
                "{function} {readable}\n{text}"
            );
            assert!(!text.contains("no parameter carries"), "{text}");
        }
        let text = text("ignored_after", true, readable);
        assert_eq!(!readable, text.contains("; the call shows 2 */"), "{text}");
        assert_eq!(readable, text.contains(" 3.0f, /*?*/ to)"), "{text}");
        // Of `six(x, y, 7, w, 1, 2.0f)`, a list with a `?` for a register
        // that is not known does not count it.
        let text = self::text("first_two_received", true, readable);
        let line = text.lines().find(|line| line.contains("six(")).unwrap();
        for (list, shown) in [("six(/*xmm0*/ ?, /*xmm1*/ ?, 7)", 1), ("six(x, y, 7)", 3)] {
            if line.contains(list) {
                let note =
                    format!("{list} /* the prototype has 6 parameters; the call shows {shown} */");
                assert!(line.contains(&note), "{text}");
            }
        }
        assert!(line.contains("; the call shows "), "{text}");
    }
}

/// A structure of more than 16 bytes is copied to the stack under System V:
/// the text lists what the registers hold, and says that this is not all,
/// also where a structure in two registers fills the count. One in registers
/// alone that all are listed for gets no such note.
#[test]
fn a_structure_passed_on_the_stack_is_not_missing_silently() {
    const NOTE: &str = "/* the arguments shown could not be checked against the prototype */";
    for (function, call) in [
        ("member_only", "->only"),
        ("member_beside", "->beside"),
        ("member_before", "->before"),
        ("virtual_only", "only("),
        ("virtual_beside", "beside("),
        ("virtual_before", "before("),
        ("virtual_nine", "nine("),
    ] {
        for readable in [false, true] {
            let text = by_value(function, readable);
            let line = text
                .lines()
                .find(|line| line.contains(call) && line.contains("return "))
                .unwrap_or_else(|| panic!("{function} {readable}\n{text}"));
            // Typed, or raw because the object is apart; the list is the same.
            let list = match function {
                "member_beside" => "(t, (uint64_t)w->a, (uint64_t)w->b",
                "member_before" => "(t, 7",
                _ => "(",
            };
            assert!(line.contains(list), "{function} {readable}\n{text}");
            let said = line.contains(NOTE)
                || line.contains("; the call shows ")
                || line.contains("?)")
                || line.contains("? /*");
            assert!(said, "{function} {readable}\n{text}");
        }
    }
    // The object and eight numbers are in the list; what other registers hold
    // is a note there and no argument.
    let text = by_value("virtual_nine", true);
    assert!(
        text.contains("the prototype has 10 parameters; the call shows 9 */"),
        "{text}"
    );
    for function in ["member_small", "virtual_small"] {
        let text = by_value(function, false);
        assert!(!text.contains("the call shows"), "{text}");
    }
}
