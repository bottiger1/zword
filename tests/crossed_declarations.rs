//! Jumps past declarations, on `tests/fixtures/crossed`: C++ built by MSVC
//! (/O1, /O2) and g++ (-O1, -O2, -Os), its source beside it. The readable text
//! has jumps into code behind values computed on the way, and C++ has no jump
//! into the scope of a variable with an initialiser ([stmt.dcl]).

use std::path::Path;
use std::process::Command;

fn readable(file: &str, function: &str) -> String {
    let image = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/crossed")
        .join(file);
    let store = (std::env::temp_dir().canonicalize().unwrap()).join(format!(
        "zword-crossed-{}-{file}-{function}",
        std::process::id()
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .arg("decompile")
        .arg(&image)
        .args([function, "--text", "--readable", "--no-pdb", "--store"])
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
/// and the declaration.
fn jumps(text: &str) -> (usize, Vec<(String, String)>) {
    // The declarations with a value in each open block.
    let mut open: Vec<Vec<usize>> = Vec::new();
    let (mut gotos, mut labels) = (Vec::new(), Vec::new());
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    for (at, line) in lines.iter().enumerate() {
        if line.starts_with('}') {
            open.pop();
        }
        let known: Vec<usize> = open.iter().flatten().copied().collect();
        if let Some(label) = line.strip_suffix(':').filter(|label| !label.contains(' ')) {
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
            open.push(Vec::new());
        }
    }
    let mut past = Vec::new();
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
        "crossed_o1.dll",
        "crossed_o2.dll",
        "crossed_o1.so",
        "crossed_o2.so",
        "crossed_os.so",
    ] {
        for function in ["into_the_middle", "out_of_a_loop"] {
            let text = readable(file, function);
            let (gotos, past) = jumps(&text);
            assert!(past.is_empty(), "{file} {function}: {past:?}\n{text}");
            count += gotos;
        }
    }
    assert!(count >= 5, "{count} jumps");
}
