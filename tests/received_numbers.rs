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

/// The function has `to` in XMM2 and the callee's third parameter is a
/// number, in XMM2: it is passed, though no instruction writes it.
#[test]
fn a_received_number_behind_a_written_argument_is_passed() {
    for readable in [false, true] {
        for (function, call) in [
            ("turned", "->turn(d, /*xmm1*/ 0, to"),
            ("turned_last", "->turn(d, /*xmm1*/ 0, to"),
            ("turned_by_one", "->turn(d, /*float*/ 1.0f /* 0x"),
            ("moved", "->move(d, 3, to)"),
            ("both", "->turn(d, from, to"),
            ("told", "->told(d, /*float*/ 2.0f /* 0x"),
            ("paired", "->pair(d, 4, two)"),
        ] {
            let text = text(function, true, readable);
            let line = text
                .lines()
                .find(|line| line.contains(call))
                .unwrap_or_else(|| panic!("{function} {readable}\n{text}"));
            assert!(
                line.contains(", to)") || line.contains(", to, ?)") || line.contains(", two)"),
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
