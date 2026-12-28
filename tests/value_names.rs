//! A program whose own names are those zword gives values and stack slots:
//! `tests/fixtures/value_names`, built by g++ and MSVC, the source beside it.
//! One word of a text is one thing: the program's names stay, and the
//! values have others.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    image: PathBuf,
    store: PathBuf,
}

impl Fixture {
    /// `image`, with the types of the file `debug` where there is one.
    fn of(image: &str, debug: Option<&str>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/value_names");
        let fixture = Self {
            image: here.join(image),
            // The store refuses redirected roots.
            store: std::env::temp_dir().canonicalize().unwrap().join(format!(
                "zword-value-names-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )),
        };
        if let Some(debug) = debug {
            let mut files = vec![fixture.image.to_str().unwrap().to_owned()];
            if debug != image {
                files.push(here.join(debug).to_str().unwrap().to_owned());
            }
            let mut arguments = vec!["types-load"];
            arguments.extend(files.iter().map(String::as_str));
            fixture.run(&arguments);
        }
        fixture
    }

    fn run(&self, arguments: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .args(arguments)
            .arg("--store")
            .arg(&self.store)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn answer(&self, function: &str, more: &[&str]) -> serde_json::Value {
        let mut arguments = vec!["decompile", self.image.to_str().unwrap(), function];
        arguments.extend(more);
        serde_json::from_str(&self.run(&arguments)).unwrap()
    }

    fn text(&self, function: &str, more: &[&str]) -> String {
        let answer = self.answer(function, more);
        answer["pseudocode"]
            .as_str()
            .unwrap_or_else(|| panic!("{function}: {answer}"))
            .to_owned()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store);
    }
}

/// Every image with types, both optimised and not.
fn typed() -> Vec<Fixture> {
    [
        ("values.so", "values.so"),
        ("slots.so", "slots.so"),
        ("stripped.so", "stripped.debug"),
        ("values.dll", "values.pdb"),
        ("slots.dll", "slots.pdb"),
    ]
    .into_iter()
    .map(|(image, debug)| Fixture::of(image, Some(debug)))
    .collect()
}

const VIEWS: [&[&str]; 2] = [&[], &["--readable"]];

/// The variables the text declares or first assigns: `uint32_t v1 = ..;`,
/// `uint32_t home_8, local_18;`.
fn variables(text: &str) -> BTreeSet<&str> {
    let mut out = BTreeSet::new();
    for line in text.lines().map(str::trim) {
        let Some(statement) = line
            .strip_suffix(';')
            .or_else(|| line.split_once(';').map(|(a, _)| a))
        else {
            continue;
        };
        if ["extern ", "//", "return", "goto ", "if "]
            .iter()
            .any(|other| line.starts_with(other))
        {
            continue;
        }
        let declared = statement
            .split_once(" = ")
            .map_or(statement, |(left, _)| left);
        let Some((_, names)) = declared.split_once(' ') else {
            continue;
        };
        out.extend(
            names
                .split(", ")
                .filter_map(|name| name.split(' ').next_back())
                .map(|name| name.trim_start_matches('*')),
        );
    }
    out
}

/// The lines of `text` that assign to exactly `name`, without a type.
fn stores(text: &str, name: &str) -> Vec<String> {
    let there = [format!("{name} = "), format!("*(uint32_t*)&{name} = ")];
    text.lines()
        .map(str::trim)
        .filter(|line| there.iter().any(|start| line.starts_with(start)))
        .map(str::to_owned)
        .collect()
}

/// `stores` writes the globals v1 and v2 once each, both the results of
/// calls: two values that are not v1 and v2.
#[test]
fn a_store_to_a_global_called_as_a_value_stays() {
    for fixture in typed() {
        for view in VIEWS {
            let text = fixture.text("stores", view);
            let shown = format!("{:?} {view:?}: {text}", fixture.image);
            let variables = variables(&text);
            for global in ["v1", "v2"] {
                assert!(!variables.contains(global), "{shown}");
                let stores = stores(&text, global);
                assert_eq!(stores.len(), 1, "{shown}");
                let value = stores[0].split_once(" = ").unwrap().1;
                assert!(variables.contains(value.trim_end_matches(';')), "{shown}");
            }
        }
    }
}

/// `functions` keeps the addresses of v3 and v4 and calls v3: no variable
/// has either name, in the image's own names (its symbols alone) or in
/// those of the types.
#[test]
fn a_function_called_as_a_value_is_no_variable() {
    let mut fixtures = typed();
    fixtures.push(Fixture::of("symbols.so", None));
    for fixture in fixtures {
        for view in VIEWS {
            let text = fixture.text("functions", view);
            let shown = format!("{:?} {view:?}: {text}", fixture.image);
            let variables = variables(&text);
            assert!(!variables.is_empty(), "{shown}");
            for function in ["v3", "v4"] {
                assert!(!variables.contains(function), "{shown}");
                assert!(text.contains(&format!("(uint64_t){function}")), "{shown}");
            }
            assert!(text.contains(" = v3("), "{shown}");
        }
    }
}

/// The enumerators v7 and v8 the text compares with, and the types v5 and
/// v6 it converts to, are no variables beside that.
#[test]
fn an_enumerator_or_type_called_as_a_value_is_no_variable() {
    for fixture in typed() {
        for view in VIEWS {
            for (function, names) in [
                ("enumerators", [["== v7", "v7"], ["== v8", "v8"]]),
                ("types", [["v5 *", "v5"], ["struct v6 *", "v6"]]),
            ] {
                let text = fixture.text(function, view);
                let variables = variables(&text);
                for [used, name] in names {
                    // `struct v6` and `v6` are two names in C.
                    assert!(
                        !text.contains(used)
                            || used.starts_with("struct")
                            || !variables.contains(name),
                        "{:?} {view:?}: {text}",
                        fixture.image
                    );
                }
            }
        }
    }
    let text = Fixture::of("stripped.so", Some("stripped.debug")).text("types", &[]);
    assert!(text.contains("    v5 *v"), "{text}");
}

/// Members and strings called `v1` are no name of the text's values: those
/// keep the numbers they have without types.
#[test]
fn members_and_strings_take_no_number() {
    for fixture in typed() {
        let answer = fixture.answer("apart", &[]);
        assert_eq!(answer["renumbered"], serde_json::Value::Null, "{answer}");
        let text = answer["pseudocode"].as_str().unwrap();
        assert!(text.contains("\"v1 and v2\""), "{text}");
    }
}

/// Functions called as the slots of their caller are named, `local_1c`: the
/// slot the parameter of `slots` is spilled to, which has no name of its own,
/// has another. The PDB names every slot there.
#[test]
fn a_function_called_as_a_stack_slot_is_no_variable() {
    let own = [
        ("slots.so", "slots.so", &["local_1c_2"][..]),
        ("slots.dll", "slots.pdb", &["a", "b", "c"][..]),
    ];
    for (image, debug, expected) in own {
        let fixture = Fixture::of(image, Some(debug));
        for view in VIEWS {
            let text = fixture.text("slots", view);
            let variables = variables(&text);
            for name in expected {
                assert!(variables.contains(name), "{image}, {name}: {text}");
            }
            for function in ["local_18", "local_1c", "local_20", "local_24"] {
                assert!(text.contains(&format!("{function}(")), "{text}");
                assert!(!variables.contains(function), "{text}");
            }
        }
    }
}

/// The rows `sweep-export` writes have the text `decompile` shows.
fn exported_as_shown(fixture: &Fixture, function: &str) {
    for view in VIEWS {
        let mut name = "rows".to_owned();
        name.extend(view.iter().copied());
        let file = fixture.store.with_extension(name);
        let mut arguments = vec![
            "sweep-export",
            fixture.image.to_str().unwrap(),
            "--output",
            file.to_str().unwrap(),
        ];
        arguments.extend(view);
        fixture.run(&arguments);
        let rows = std::fs::read_to_string(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        // After the sweep, which reads the callees too.
        let text = fixture.text(function, view);
        use base64::Engine as _;
        assert!(
            rows.lines().any(|row| {
                let encoded = row.split('\t').nth(2).unwrap();
                let row = base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .unwrap();
                String::from_utf8(row).unwrap().trim_end() == text.trim_end()
            }),
            "{view:?}: {text}"
        );
    }
}

/// The answer says which names it changed; its rows, its pages and the
/// sweep's file show the same text; without types nothing changes.
#[test]
fn every_answer_shows_the_same_names() {
    let fixture = Fixture::of("stripped.so", Some("stripped.debug"));
    let answer = fixture.answer("stores", &[]);
    let whole = answer["pseudocode"].as_str().unwrap();
    assert_eq!(
        answer["renumbered"]["values"],
        serde_json::json!([
            {"name": "v101", "was": "v1"},
            {"name": "v102", "was": "v2"},
        ]),
        "{answer}"
    );
    exported_as_shown(&fixture, "stores");
    for (image, debug) in [("slots.dll", "slots.pdb"), ("slots.so", "slots.so")] {
        exported_as_shown(&Fixture::of(image, Some(debug)), "slots");
    }
    let plain = fixture.answer("stores", &["--no-annotations"]);
    assert_eq!(plain["renumbered"], serde_json::Value::Null);
    let plain = plain["pseudocode"].as_str().unwrap();
    assert!(plain.contains("uint32_t v1 = "), "{plain}");
    assert!(!whole.contains("uint32_t v1 = "), "{whole}");
}

/// One build gives `take` the function v3, the other the value the text
/// numbers third: the lines differ, as the code does.
#[test]
fn a_diff_tells_a_function_from_the_value_of_its_number() {
    let old = Fixture::of("passed_old.so", None);
    let new = old.image.with_file_name("passed_new.so");
    let pair = old.run(&[
        "diff",
        old.image.to_str().unwrap(),
        new.to_str().unwrap(),
        "--view",
        "pair",
        "--function",
        "use",
    ]);
    let pair: serde_json::Value = serde_json::from_str(&pair).unwrap();
    let lines = pair["pseudocode_diff"]["hunk_lines"].as_array().unwrap();
    for kind in ["-", "+"] {
        assert!(
            lines
                .iter()
                .any(|line| line["kind"] == kind
                    && line["text"].as_str().unwrap().contains(" = take(")),
            "{kind}: {pair}"
        );
    }
}

/// A page of a function has the names and types of that part of the whole
/// text, wherever it starts. (The structures it needs are defined on it
/// again, and only the whole drops the note on a return that the prototype
/// proves. Without the lines before it a page of `types` and `stores` of an
/// ELF may cast a parameter less, or show a member by its address.)
#[test]
fn a_page_shows_the_names_of_the_whole() {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    for fixture in typed() {
        let pdb = fixture.image.extension().unwrap() == "dll";
        for function in ["slots", "types", "stores"] {
            let plain = |text: &str| text.replace("return /*?*/ ", "return ");
            let whole = plain(&fixture.text(function, &[]));
            let mut pages = 0;
            for offset in 3.. {
                let page = plain(&fixture.text(function, &["--offset", &offset.to_string()]));
                let body: Vec<&str> = page
                    .lines()
                    .rev()
                    .take_while(|line| !line.starts_with("};") && !line.starts_with("} "))
                    .collect();
                if body.len() < 3 {
                    break;
                }
                pages += 1;
                for (line, there) in body.iter().zip(whole.lines().rev()) {
                    if pdb {
                        assert_eq!(*line, there, "{function} from {offset}: {whole}");
                    }
                    // `int five = `, `v106 = `: the same variable, declared alike.
                    let given = |line: &str| line.split_once(" = ").map(|(to, _)| to.to_owned());
                    if !line.contains("->") {
                        assert_eq!(given(line), given(there), "{function} from {offset}");
                    }
                    let names = line.split(|c| !word(c));
                    for name in names.filter(|name| name.starts_with(|c: char| !c.is_numeric())) {
                        assert!(
                            name.is_empty()
                                || name.starts_with("uint")
                                || whole.split(|c| !word(c)).any(|w| w == name),
                            "{function} from {offset}: `{name}` of `{line}` is not in {whole}"
                        );
                    }
                }
            }
            assert!(pages > 1, "{function}: {whole}");
        }
    }
}

/// A user saves a structure under the name the text prints for one of its own,
/// with the members of `v6` in the source, and types a variable with it.
#[test]
fn a_type_saved_under_a_printed_name_is_not_the_structure_of_the_text() {
    let fixture = Fixture::of("stripped.so", None);
    let image = fixture.image.to_str().unwrap();
    for view in VIEWS {
        let text = fixture.text("types", view);
        assert!(text.contains("struct s_11f0_1 {"), "{text}");
        assert!(text.contains("v6->field_8"), "{text}");
    }
    let plain = VIEWS.map(|view| fixture.text("types", view));
    let own = "struct s_11f0_1 { float x; float y; };";
    fixture.run(&["types-define", image, "--c", own]);
    // The text does not use it yet.
    assert_eq!(VIEWS.map(|view| fixture.text("types", view)), plain);
    fixture.run(&[
        "types-apply",
        image,
        "--address",
        "0x11f0",
        "--variable",
        "v2",
        "--type",
        "struct s_11f0_1 *",
    ]);
    for view in VIEWS {
        let text = fixture.text("types", view);
        assert!(!text.contains("struct s_11f0_1 {"), "{text}");
        assert!(text.contains("struct s_11f0_1 *v2 = "), "{text}");
        assert!(text.contains("v2->x = "), "{text}");
        assert!(text.contains("struct s_11f0_101 {"), "{text}");
        assert!(text.contains("struct s_11f0_101 *v6 = "), "{text}");
        assert!(text.contains("v6->field_8"), "{text}");
    }
    let answer = fixture.answer("types", &[]);
    assert_eq!(
        answer["renumbered"]["values"],
        serde_json::json!([{"name": "s_11f0_101", "was": "s_11f0_1"}]),
        "{answer}"
    );
    let none = fixture.text("types", &["--no-types"]);
    assert_eq!(none, plain[0]);
}
