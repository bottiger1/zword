//! Parts of functions in the readable view, through the CLI.
//!
//! `tests/fixtures/part_rows` (see its README): `walk` prints its parts in
//! `parts.dll`, `start` leaves out what its test decides, and
//! `reserve` jumps to a cold part in `parts.so`. `tests/fixtures/owner_frame`
//! has parts that use the frame of their function.

use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    process::{Command, Stdio},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

#[path = "common/native_fixtures.rs"]
mod fixtures;
#[path = "common/named_exports.rs"]
mod named_exports;

const DLL: &str = "part_rows/parts.dll";
const ELF: &str = "part_rows/parts.so";
const FRAMES: &str = "owner_frame/frames.dll";

/// Status, text and details of a row by its address.
type Rows = BTreeMap<String, (String, String, Value)>;

fn zword(store: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .args(args)
        .arg("--store")
        .arg(store)
        .stderr(Stdio::null())
        .output()
        .expect("running zword");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{args:?}: {stdout}");
    serde_json::from_str(stdout.trim()).unwrap_or_else(|error| panic!("{error}: {stdout}"))
}

/// The rows an export of `image` writes to the new file `name`, and the
/// command's summary.
fn export(scratch: &Path, store: &str, image: &str, name: &str, flags: &[&str]) -> (Rows, Value) {
    let (image, output) = (named_exports::fixture(image), scratch.join(name));
    let mut args = vec!["sweep-export", image.to_str().unwrap()];
    args.extend(["--workers", "1", "--output", output.to_str().unwrap()]);
    args.extend(flags);
    let summary = zword(&scratch.join(store), &args);
    let rows = fs::read_to_string(&output)
        .unwrap()
        .lines()
        .map(|row| {
            let fields: Vec<&str> = row.split('\t').collect();
            let text = String::from_utf8(STANDARD.decode(fields[2]).unwrap()).unwrap();
            let details = serde_json::from_str(fields[3]).unwrap();
            (fields[0].to_owned(), (fields[1].to_owned(), text, details))
        })
        .collect();
    (rows, summary)
}

fn parts(rows: &Rows) -> Vec<&str> {
    let part = rows.iter().filter(|(_, row)| row.0 == "part");
    part.map(|(address, _)| address.as_str()).collect()
}

/// MSVC describes `walk` and `start` with three unwind rows each. The text
/// of `walk` has its loop. That of `start` ends at a test the image decides,
/// so the row behind the test is printed nowhere else and keeps its text.
#[test]
fn a_chained_row_is_one_line_where_its_owner_prints_its_code() {
    let scratch = fixtures::Scratch::new("part-chained");
    let (rows, summary) = export(&scratch.0, "s", DLL, "r.tsv", &["--readable"]);
    let of_walk = "// part of walk (0x180001170), printed there";
    assert_eq!(rows["0x180001188"].1, of_walk);
    assert_eq!(rows["0x1800011f3"].1, of_walk);
    let details = &rows["0x180001188"].2;
    assert_eq!(
        details["part_of"],
        json!({"address": "0x180001170", "status": "complete"})
    );
    assert_eq!(details["status"], "complete", "the part's own text");
    let walk = &rows["0x180001170"];
    assert_eq!(walk.0, "complete");
    assert!(walk.1.contains("complain(\"over the limit\""), "{}", walk.1);
    assert!(walk.2.get("part_of").is_none());

    let (status, kept, details) = &rows["0x1800010af"];
    assert_eq!(status, "complete");
    assert!(kept.starts_with("// part of start: chained unwind record"));
    assert!(kept.contains("the queue is misplaced"), "{kept}");
    assert!(kept.contains("\"in start\""), "{kept}");
    assert!(details.get("part_of").is_none());
    assert!(!rows["0x180001070"].1.contains("the queue is misplaced"));

    assert_eq!(parts(&rows).len(), 3);
    assert_eq!(summary["parts"], 3);

    // The default view has each row's own text.
    let (rows, summary) = export(&scratch.0, "s", DLL, "d.tsv", &[]);
    assert_eq!(parts(&rows).len(), 0);
    assert_eq!(summary["parts"], 0);
    assert!(rows["0x180001188"].1.contains("over the limit"));
}

/// gcc's cold parts of `reserve` and `start` have the lines their owners
/// print. That of `walk` saves a value over a call, in a place of the frame
/// the owner's text does not show: not all of its code is printed there.
#[test]
fn a_cold_part_is_one_line_where_its_owner_prints_its_code() {
    let scratch = fixtures::Scratch::new("part-cold");
    let (rows, _) = export(&scratch.0, "s", ELF, "r.tsv", &["--readable"]);
    assert_eq!(parts(&rows), ["0x1063", "0x1087"]);
    assert_eq!(
        rows["0x1063"].1,
        "// part of reserve (0x1170), printed there"
    );
    let reserve = &rows["0x1170"].1;
    assert!(reserve.contains("complain(\"no room left\""), "{reserve}");
    assert!(reserve.contains("complain(\"in reserve\""), "{reserve}");
    let start = &rows["0x11c0"].1;
    assert!(start.contains("the queue is misplaced"), "{start}");
    assert!(start.contains("\"in start\""), "{start}");
    let kept = &rows["0x1044"].1;
    assert!(
        kept.starts_with("// part of walk: cold part (observed)\n"),
        "{kept}"
    );
    assert!(kept.contains("over the limit"), "{kept}");
}

/// A user's correction of the owner decides anew what its parts print, in a
/// store that was swept before as in a new one. `void walk` prints no result,
/// so the code that makes it stands only in the part's own text.
#[test]
fn a_correction_of_the_owner_is_seen_by_its_parts() {
    let scratch = fixtures::Scratch::new("part-corrected");
    let (before, summary) = export(&scratch.0, "old", DLL, "a.tsv", &["--readable"]);
    assert_eq!(before["0x180001188"].0, "part");
    let id = summary["binary_id"].as_str().unwrap();
    let correct = |store: &str, args: &[&str]| {
        let answer = zword(&scratch.0.join(store), args);
        assert_eq!(answer["status"], "applied", "{answer}");
    };
    let apply = |store: &str| {
        let kind = "struct list { int size; int limit; int *items; int total; };";
        correct(store, &["types-define", id, "--c", kind]);
        let signature = "void walk(struct list *list, int by)";
        let at = ["--address", "0x180001170", "--signature", signature];
        correct(store, &[&["types-apply", id][..], &at].concat());
    };
    let rename = |store: &str| {
        let what = ["--kind", "function_name", "--address", "0x180001170"];
        let value = ["--value", "scan"];
        correct(store, &[&["annotate", id][..], &what, &value].concat());
    };
    named_exports::decompile(&scratch.0.join("new"), DLL, "waiting", &[]);

    rename("old");
    let (renamed, _) = export(&scratch.0, "old", DLL, "b.tsv", &["--readable"]);
    assert_eq!(
        renamed["0x180001188"].1,
        "// part of scan (0x180001170), printed there"
    );
    apply("old");
    let (after, _) = export(&scratch.0, "old", DLL, "c.tsv", &["--readable"]);
    assert!(after["0x180001170"].1.contains("void scan("));
    let (status, text, _) = &after["0x180001188"];
    assert_eq!(status, "complete");
    assert!(text.contains("over the limit"), "{text}");

    rename("new");
    apply("new");
    let (fresh, _) = export(&scratch.0, "new", DLL, "d.tsv", &["--readable"]);
    for (address, (status, text, _)) in &fresh {
        assert_eq!((status, text), (&after[address].0, &after[address].1));
    }
    assert_eq!(fresh.len(), after.len());
}

/// `decompile --readable` at a part's start says where its code is printed
/// and how to get its own text, which every other form of the call gives.
#[test]
fn decompile_names_the_owner_and_how_to_get_the_part_s_text() {
    let scratch = fixtures::Scratch::new("part-asked");
    let ask =
        |address: &str, more: &[&str]| named_exports::decompile(&scratch.0, DLL, address, more);
    let part = "0x180001188";
    let answer = ask(part, &["--readable"]);
    let text = answer["pseudocode"].as_str().unwrap();
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some("// part of walk (0x180001170), printed there")
    );
    assert!(lines.next().unwrap().contains("--assume-entry"), "{text}");
    assert_eq!(lines.next(), None);
    assert_eq!(answer["status"], "part");
    assert_eq!(answer["part_of"]["address"], "0x180001170");
    for more in [&["--readable", "--assume-entry"][..], &[]] {
        let answer = ask(part, more);
        let text = answer["pseudocode"].as_str().unwrap();
        assert!(text.contains("over the limit"), "{more:?}: {text}");
        assert_eq!(answer["status"], "complete", "{more:?}");
        assert!(answer.get("part_of").is_none(), "{more:?}");
    }
    // A part its owner does not print answers with its text.
    let answer = ask("0x1800010af", &["--readable"]);
    let text = answer["pseudocode"].as_str().unwrap();
    assert!(text.contains("the queue is misplaced"), "{text}");
    assert_eq!(answer["status"], "complete");
}

/// The loops of `loop` and `indexed` are parts that keep their text. `p` and
/// `q` of the source are 0x20 and 0x30 above the stack pointer `loop` and its
/// part run with.
#[test]
fn a_part_names_the_frame_as_the_text_of_its_function_does() {
    let scratch = fixtures::Scratch::new("part-frame");
    let (rows, _) = export(&scratch.0, "s", FRAMES, "r.tsv", &["--readable"]);
    let (owner, part) = (&rows["0x180001150"].1, &rows["0x1800011ed"].1);
    assert!(
        part.starts_with("// part of loop: chained unwind record"),
        "{part}"
    );
    let frame = "    struct frame_loop &frame = *(struct frame_loop *)rsp; /*~ the frame of loop, whose text has the structure */";
    assert_eq!(part.matches(frame).count(), 1, "{part}");
    assert!(!part.contains("struct frame_loop {"), "{part}");
    // `take(&q, &p)`, `q.p.y += p.x`, `q.c[2] = i` and `q.a ^= ..`.
    for (line, offset) in [
        ("(&frame.obj_48, &frame.obj_58);", 0x30),
        (" += frame.obj_58.f_0;", 0x20),
        ("frame.obj_48.f_e = i;", 0x3e),
        ("frame.obj_48.f_0 = ", 0x30),
    ] {
        for text in [owner, part] {
            assert!(text.contains(line), "{line} ({offset:#x}): {text}");
        }
    }
    let size = "struct frame_loop frame __attribute__((aligned(16))) /*~*/; /*~ 0x78 bytes from rsp - 0x78 */";
    assert!(owner.contains(size), "{owner}");
    let code = |text: &str| {
        let lines = text.lines().filter(|line| !line.starts_with("//"));
        let code: Vec<&str> = lines.map(|line| line.split("/*").next().unwrap()).collect();
        code.join("\n")
    };
    assert!(!code(part).replace(" *)rsp;", "").contains("rsp"), "{part}");

    // The array `v`, by an index too.
    let part = &rows["0x180001079"].1;
    for line in [
        "(uint64_t)&frame.arr_38 + ",
        "frame.arr_38[0] = ",
        "(frame.arr_38, 0x10",
    ] {
        assert!(part.contains(line), "{line}: {part}");
    }
    assert!(!code(part).replace(" *)rsp;", "").contains("rsp"), "{part}");

    // One text is the row's; the part's own has its addresses, as the
    // default view does.
    let ask = |more: &[&str]| named_exports::decompile(&scratch.0, FRAMES, "0x1800011ed", more);
    let text = |answer: Value| answer["pseudocode"].as_str().unwrap().trim_end().to_owned();
    assert_eq!(text(ask(&["--readable"])), rows["0x1800011ed"].1.trim_end());
    for more in [&["--readable", "--assume-entry"][..], &[]] {
        let own = text(ask(more));
        assert!(!own.contains("frame."), "{more:?}: {own}");
        for address in ["(rsp + 0x30, rsp + 0x20", "(rsp + 0x3e) = "] {
            assert!(own.contains(address), "{more:?}: {own}");
        }
    }
}
