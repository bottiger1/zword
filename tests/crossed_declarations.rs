//! Jumps past declarations, on `tests/fixtures/crossed`: C++ built by MSVC
//! (/O1, /O2) and g++ (-O1, -O2, -Os), its source beside it. The text
//! has jumps into code behind values computed on the way, and C++ has no jump
//! into the scope of a variable with an initialiser ([stmt.dcl]).

use std::path::Path;
use std::process::Command;

fn text(file: &str, function: &str, view: &[&str]) -> String {
    let image = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(file);
    let store = (std::env::temp_dir().canonicalize().unwrap()).join(format!(
        "zword-crossed-{}-{}-{function}{}",
        std::process::id(),
        file.replace('/', "-"),
        view.concat()
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .arg("decompile")
        .arg(&image)
        .args([function, "--text", "--no-pdb"])
        .args(view)
        .arg("--store")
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

/// The jumps of `text`, and those that come past an initialiser: the label
/// and the declaration. A `case` label is jumped to from the `switch`.
fn jumps(text: &str) -> (usize, Vec<(String, String)>) {
    // The declarations with a value in each open block.
    let mut open: Vec<Vec<usize>> = Vec::new();
    // What was declared where each open block starts.
    let mut before: Vec<Vec<usize>> = Vec::new();
    let mut past = Vec::new();
    let (mut gotos, mut labels) = (Vec::new(), Vec::new());
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    for (at, line) in lines.iter().enumerate() {
        if line.starts_with('}') {
            open.pop();
            before.pop();
        }
        let known: Vec<usize> = open.iter().flatten().copied().collect();
        if line.starts_with("case ") || *line == "default:" {
            let from = before.last().unwrap();
            for at in known.iter().filter(|at| !from.contains(at)) {
                past.push(((*line).to_owned(), lines[*at].to_owned()));
            }
        } else if let Some(label) = line.strip_suffix(':').filter(|label| !label.contains(' ')) {
            labels.push((label, known));
        } else if let Some((_, label)) = line.split_once("goto ") {
            gotos.push((label.trim_end_matches(';'), known));
        } else if let Some((left, _)) = line.split_once(" = ")
            && left.contains(' ')
            && !left.contains(['(', '[', '.', '>'])
            && let Some(block) = open.last_mut()
        {
            block.push(at);
        }
        if line.ends_with('{') {
            before.push(open.iter().flatten().copied().collect());
            open.push(Vec::new());
        }
    }
    for (label, from) in &gotos {
        let (_, to) = labels.iter().find(|(name, _)| name == label).unwrap();
        for at in to.iter().filter(|at| !from.contains(at)) {
            past.push(((*label).to_owned(), lines[*at].to_owned()));
        }
    }
    (gotos.len(), past)
}

#[test]
fn no_jump_comes_past_an_initialiser() {
    let mut count = 0;
    for file in [
        "crossed/crossed_o1.dll",
        "crossed/crossed_o2.dll",
        "crossed/crossed_o1.so",
        "crossed/crossed_o2.so",
        "crossed/crossed_os.so",
    ] {
        for function in ["into_the_middle", "out_of_a_loop"] {
            for view in [&[][..], &["--readable"]] {
                let text = text(file, function, view);
                let (gotos, past) = jumps(&text);
                assert!(past.is_empty(), "{file} {function}: {past:?}\n{text}");
                count += gotos;
            }
        }
    }
    assert!(count >= 10, "{count} jumps");
}

/// Two cases of the `switch` in `switch_flow.c` compute a value of their own.
#[test]
fn no_case_label_comes_past_an_initialiser() {
    for view in [&[][..], &["--readable"]] {
        let text = text("bindiff_data/switch_flow_base.dll", "f_loop", view);
        assert!(text.contains("case 6:"), "{text}");
        let (_, past) = jumps(&text);
        assert!(past.is_empty(), "{past:?}\n{text}");
    }
}
