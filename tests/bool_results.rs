//! What calls leave in RAX above the `bool` a function returns, on the MSVC
//! build of tests/fixtures/bool_results/matches.cpp with its PDB: no part of
//! the result, so nothing reads it.

use std::process::Command;

fn text(function: &str, readable: bool) -> String {
    let folder = std::env::temp_dir().join(format!(
        "zword-bool-results-{}-{function}-{readable}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&folder);
    let store = folder.to_str().unwrap();
    let base = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/bool_results/matches"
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
    run(&["types-load", &image, &pdb, "--store", store]);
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

/// The source uses the `double` of all three calls and nothing else of them.
#[test]
fn a_number_is_all_a_call_before_a_bool_result_gives() {
    for readable in [false, true] {
        let text = text("matches", readable);
        assert!(!text.contains("// partial"), "{text}");
        assert!(!text.contains("__result_xmm0"), "{text}");
        for call in ["number(text)", "number(wanted)"] {
            let given = text
                .lines()
                .filter(|line| line.contains(call))
                .collect::<Vec<_>>();
            assert_eq!(given.len(), if call == "number(text)" { 1 } else { 2 });
            assert!(
                given.iter().all(|line| {
                    // Or where it is compared or converted.
                    line.trim().starts_with("double v")
                        || readable
                            && (line.contains(&format!("(float){call}"))
                                || line.contains(&format!("if ({call} == 3.0)")))
                }),
                "{text}"
            );
        }
        // The integer one is compared.
        assert!(text.contains("order(text, wanted)"), "{text}");
    }
}

/// A function returning all of RAX keeps what is returned there.
#[test]
fn an_integer_a_call_returns_is_still_the_result() {
    let text = text("keeps", false);
    assert!(text.contains("return (int32_t)order(text, "), "{text}");
}
