//! A note that a call shows fewer arguments than its callee has parameters
//! says how many it shows. Here the arguments in the printed list are
//! counted a second time, with a reader of its own, for every such call in
//! the fixtures that have type information.

use std::path::{Path, PathBuf};
use std::process::Command;

use base64::Engine as _;

/// The images below `folder` with a PDB beside them.
fn with_pdb(folder: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            with_pdb(&path, out);
        } else if path.extension().is_some_and(|end| end == "pdb") {
            out.extend(
                ["dll", "exe"]
                    .map(|end| path.with_extension(end))
                    .into_iter()
                    .filter(|image| image.exists()),
            );
        }
    }
}

/// The texts of all functions of `image`, as they are and readable.
fn texts(image: &Path, number: usize) -> Vec<String> {
    let folder = std::env::temp_dir().join(format!("zword-shown-{}-{number}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let store = folder.join("store");
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .args(args)
            .args(["--store", store.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let name = image.to_str().unwrap();
    let pdb = image.with_extension("pdb");
    match pdb.exists() {
        true => run(&["types-load", name, pdb.to_str().unwrap()]),
        false => run(&["types-load", name]),
    }
    let mut out = Vec::new();
    for readable in [false, true] {
        let list = folder.join(format!("{readable}.tsv"));
        let mut args = vec!["sweep-export", name, "--output", list.to_str().unwrap()];
        if readable {
            args.push("--readable");
        }
        run(&args);
        for line in std::fs::read_to_string(&list).unwrap().lines() {
            let Some(text) = line.split('\t').nth(2) else {
                continue;
            };
            let text = text.trim_end_matches('=');
            let bytes = base64::engine::general_purpose::STANDARD_NO_PAD
                .decode(text)
                .unwrap();
            out.push(String::from_utf8(bytes).unwrap());
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
    out
}

/// `line` with every literal and every note in it blanked out.
fn blanked(line: &str) -> Vec<u8> {
    let mut out = line.as_bytes().to_vec();
    let mut at = 0;
    while at < out.len() {
        let end = if out[at] == b'"' {
            let mut end = at + 1;
            while out[end] != b'"' {
                end += 1 + usize::from(out[end] == b'\\');
            }
            end + 1
        } else if out[at..].starts_with(b"/*") {
            at + line[at..].find("*/").unwrap() + 2
        } else {
            at += 1;
            continue;
        };
        // A literal is a value, a note is nothing.
        let fill = if out[at] == b'"' { b'0' } else { b' ' };
        out[at..end].fill(fill);
        at = end;
    }
    out
}

/// The arguments with a value in the list that ends last before `note`.
fn counted(line: &str, note: usize) -> usize {
    let code = blanked(line);
    let mut at = code[..note].iter().rposition(|c| *c != b' ').unwrap();
    assert_eq!(code[at], b')', "{line}");
    let (mut depth, mut shown, mut value) = (0, 0, Vec::new());
    // From the end of the list to its start.
    loop {
        match code[at] {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' => depth -= 1,
            _ => {}
        }
        if depth == 0 || depth == 1 && code[at] == b',' {
            shown += usize::from(!value.is_empty() && value != b"?");
            value.clear();
            if depth == 0 {
                return shown;
            }
        } else if code[at] != b' ' && !(depth == 1 && code[at] == b')' && value.is_empty()) {
            value.push(code[at]);
        }
        at -= 1;
    }
}

#[test]
fn the_number_a_note_gives_is_that_of_the_arguments_in_the_list() {
    for (list, shown) in [
        ("f(a(1, 2), /*xmm1*/ ?, \",\", b /* r9=1? */)", 3),
        ("f(?)", 0),
        ("f()", 0),
        ("f((x))", 1),
    ] {
        assert_eq!(counted(list, list.len()), shown, "{list}");
    }
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut images = vec![folder.join("received_numbers/by_value_gcc.so")];
    with_pdb(&folder, &mut images);
    let mut notes = 0;
    for (number, image) in images.iter().enumerate() {
        for text in texts(image, number) {
            for line in text.lines().filter(|line| !line.starts_with("//")) {
                for (at, _) in line.match_indices("/* the prototype has ") {
                    let note = line[at..].split_once(" */").unwrap().0;
                    let Some((prototype, shown)) = note.split_once("; the call shows ") else {
                        continue;
                    };
                    let parameters = prototype.split(' ').nth(4).unwrap();
                    let (parameters, shown): (usize, usize) =
                        (parameters.parse().unwrap(), shown.parse().unwrap());
                    assert_eq!(shown, counted(line, at), "{image:?}\n{text}");
                    assert!(shown < parameters, "{image:?}\n{text}");
                    notes += 1;
                }
            }
        }
    }
    // So that the test does not pass because nothing has a note.
    assert!(notes >= 20, "{notes}");
}
