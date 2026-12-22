//! Vtable stores name the class the image's RTTI gives the table, on
//! `tests/fixtures/vtable_names`. The expected classes and offsets are those
//! of `vtables.cpp` and `other.cpp` under each ABI; see the README there.

use std::path::Path;

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

fn text(store: &Path, image: &str, function: &str) -> String {
    let answer = exports::decompile(store, &format!("vtable_names/{image}"), function, &[]);
    exports::body(&answer)
}

fn readable(store: &Path, image: &str, function: &str) -> String {
    let image = format!("vtable_names/{image}");
    exports::body(&exports::decompile(
        store,
        &image,
        function,
        &["--readable"],
    ))
}

/// The names the one `// assumes:` line of `text` gives as assumed vtables,
/// and the address of each.
fn assumed(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("typeinfo of a class"))
        .collect();
    let [line] = lines[..] else {
        assert!(lines.is_empty(), "{text}");
        return Vec::new();
    };
    let clause = "tables of the form {offset, typeinfo of a class, code...} are the classes' \
                  vtables: ";
    let (before, list) = line.split_once(clause).expect(line);
    assert!(before.starts_with("// assumes: "), "{line}");
    list.split("), ")
        .map(|row| {
            let (name, address) = row.trim_end_matches(')').split_once(" (").expect(row);
            assert!(address.starts_with("g_"), "{row}");
            (name.to_owned(), address.to_owned())
        })
        .collect()
}

/// The text of the one function `function` calls or jumps to whose text
/// stores a vtable.
fn constructor(store: &Path, image: &str, function: &str) -> String {
    let outer = text(store, image, function);
    let mut found = Vec::new();
    for part in outer.split("sub_").skip(1) {
        let address: String = part.chars().take_while(char::is_ascii_hexdigit).collect();
        let inner = text(store, image, &format!("0x{address}"));
        if inner.contains("::vftable") && !found.contains(&inner) {
            found.push(inner);
        }
    }
    assert_eq!(found.len(), 1, "{image} {function}:\n{outer}");
    found.remove(0)
}

/// The names of the vtables `text` takes the address of, each once.
fn vtables(text: &str) -> Vec<String> {
    let mut names: Vec<String> = text
        .split("(uint64_t)&")
        .skip(1)
        .filter_map(|rest| {
            let end = rest.find([';', ','])?;
            rest[..end]
                .contains("::vftable")
                .then(|| rest[..end].to_owned())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

#[test]
fn stores_name_the_class_and_the_subobject() {
    let store = fixtures::Scratch::new("vtable_names");
    // MSVC also stores the table of the base when an inlined destructor
    // reaches it; GCC drops those stores, which nothing reads.
    for (image, function, expected) in [
        (
            "vtables.dll",
            "make_circle",
            &["Circle::vftable", "Shape::vftable"][..],
        ),
        (
            "vtables.dll",
            "make_button",
            &[
                "Button::vftable",
                "Button::vftable_at_0x10",
                "Label::vftable",
                "Shape::vftable",
            ],
        ),
        (
            "vtables.dll",
            "make_holders",
            &["Holder<double>::vftable", "Holder<int>::vftable"],
        ),
        (
            "vtables.dll",
            "make_local",
            &["`make_local'::`2'::Inner::vftable"],
        ),
    ] {
        let text = text(&store.0, image, function);
        assert_eq!(vtables(&text), expected, "{image} {function}:\n{text}");
        assert!(
            !text.contains("(uint64_t)&g_"),
            "{image} {function}:\n{text}"
        );
    }
}

/// (image, function, the classes' tables it stores) of the stripped GCC
/// images. Code uses the rows of `rows.so` in every way it uses a vtable, and
/// they are none, so nothing in such an image proves a vtable.
const BY_FORM: &[(&str, &str, &[&str])] = &[
    ("vtables.so", "make_circle", &["Circle::vftable"]),
    (
        "vtables.so",
        "make_button",
        &["Button::vftable", "Button::vftable_at_0x10"],
    ),
    (
        "vtables.so",
        "make_holders",
        &["Holder<double>::vftable", "Holder<int>::vftable"],
    ),
    ("proofs.so", "make_file", &["File::vftable"]),
    (
        "proofs.so",
        "make_button",
        &["Button::vftable", "Button::vftable_at_0x10"],
    ),
    ("proofs.so", "new_sum", &["Sum::vftable"]),
    ("proofs.so", "make_sum", &["Sum::vftable"]),
    ("proofs.so", "make_plain", &["Plain::vftable"]),
    ("rows.so", "open_serial", &["Serial::vftable"]),
    ("rows.so", "setup_serial", &["Serial::vftable"]),
    ("rows.so", "setup_quota", &["Quota::vftable"]),
    (
        "rows.so",
        "setup_pair",
        &["Pair::vftable", "Pair::vftable_at_0x10"],
    ),
];

#[test]
fn a_table_without_a_symbol_keeps_its_address() {
    let store = fixtures::Scratch::new("vtable_names_unproven");
    for &(image, function, _) in BY_FORM.iter().chain(&[
        ("rows.so", "reuse", &[][..]),
        ("vtables.so", "make_hidden", &[]),
    ]) {
        let answer = exports::decompile(&store.0, &format!("vtable_names/{image}"), function, &[]);
        let text = exports::body(&answer);
        assert!(
            !text.contains("vftable") && text.contains("(uint64_t)&g_"),
            "{image} {function}:\n{text}"
        );
        assert!(answer["classes"]["vtables"].is_null(), "{answer}");
        assert!(!answer.to_string().contains("::vftable"), "{answer}");
    }
}

/// The readable text names them, and says what that rests on: the address of
/// each is in the default text.
#[test]
fn the_readable_text_assumes_the_form_is_a_vtable() {
    let store = fixtures::Scratch::new("vtable_names_assumed");
    for &(image, function, expected) in BY_FORM {
        let plain = text(&store.0, image, function);
        let shown = readable(&store.0, image, function);
        assert_eq!(vtables(&shown), expected, "{image} {function}:\n{shown}");
        let (names, addresses): (Vec<String>, Vec<String>) = {
            let mut rows = assumed(&shown);
            rows.sort();
            rows.into_iter().unzip()
        };
        assert_eq!(names, expected, "{image} {function}:\n{shown}");
        for address in addresses {
            assert!(
                plain.contains(&format!("&{address}")) && !shown.contains(&format!("&{address}")),
                "{image} {function}:\n{plain}\n{shown}"
            );
        }
    }
    // The quiet text has the line as well.
    let image = "vtable_names/proofs.so";
    let answer = exports::decompile(&store.0, image, "make_plain", &["--readable", "--quiet"]);
    let text = exports::body(&answer);
    assert_eq!(assumed(&text).len(), 1, "{text}");
    // What the image proves is no assumption, and stays listed.
    let answer = exports::decompile(
        &store.0,
        "vtable_names/vtables.dll",
        "make_button",
        &["--readable"],
    );
    let text = exports::body(&answer);
    assert_eq!(vtables(&text).len(), 4, "{text}");
    assert!(assumed(&text).is_empty(), "{text}");
    assert_eq!(answer["classes"]["vtables"].as_array().unwrap().len(), 4);
}

/// The rows of `registry.cpp` are no vtables, whatever stores their address
/// and wherever: at the start of an object, two in one object, from a
/// function the row holds, on a stack place that held an object of a base.
#[test]
fn rows_with_a_type_info_are_no_vtables() {
    let store = fixtures::Scratch::new("vtable_names_rows_of_data");
    for image in ["registry.so", "registry_symbols.so"] {
        for function in [
            "choose_config",
            "choose_limits",
            "choose_dog",
            "read_config",
            "read_dog",
            "new_reader",
            "read_both",
            "enter",
            "use_animal_then_reader",
        ] {
            let text = text(&store.0, image, function);
            assert!(!text.contains("vftable"), "{image} {function}:\n{text}");
        }
    }
}

/// `sweep-export` writes the same two texts.
#[test]
fn an_exported_row_reads_as_the_answer() {
    use base64::Engine as _;
    let store = fixtures::Scratch::new("vtable_names_export");
    for more in [&[][..], &["--readable"]] {
        let output = store.0.join(format!("rows{}.tsv", more.len()));
        let run = std::process::Command::new(env!("CARGO_BIN_EXE_zword"))
            .arg("sweep-export")
            .arg(exports::fixture("vtable_names/proofs.so"))
            .arg("--output")
            .arg(&output)
            .args(more)
            .arg("--store")
            .arg(&store.0)
            .output()
            .expect("running zword");
        assert!(run.status.success(), "{run:?}");
        let rows = std::fs::read_to_string(&output).unwrap();
        let texts: Vec<String> = rows
            .lines()
            .flat_map(|row| row.split('\t'))
            .filter_map(|cell| {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(cell)
                    .ok()?;
                String::from_utf8(bytes).ok()
            })
            .collect();
        let plain: Vec<&String> = texts
            .iter()
            .filter(|text| text.contains("Plain::vftable"))
            .collect();
        if more.is_empty() {
            assert!(!rows.is_empty() && !texts.iter().any(|t| t.contains("::vftable")));
        } else {
            assert_eq!(plain.len(), 1, "{texts:?}");
            assert_eq!(assumed(plain[0])[0].0, "Plain::vftable", "{}", plain[0]);
        }
    }
}

/// Two files each have a class `Hidden` in an anonymous namespace: their
/// tables read apart, by their addresses.
#[test]
fn classes_of_one_name_are_told_apart() {
    let store = fixtures::Scratch::new("vtable_names_hidden");
    {
        let (image, class) = ("vtables.dll", "`anonymous namespace'::Hidden::vftable_");
        let first = vtables(&text(&store.0, image, "make_hidden"));
        let second = vtables(&constructor(&store.0, image, "make_other_hidden"));
        assert_eq!((first.len(), second.len()), (1, 1), "{image}");
        assert_ne!(first, second, "{image}");
        for name in [&first[0], &second[0]] {
            assert!(name.starts_with(class), "{image}: {name}");
        }
    }
}

/// `Both` holds a Left at 0, a Right and one Shape. Its Itanium vtables may
/// share class and offset with a construction vtable, which has the RTTI of
/// the class under construction, so each name has its address. An MSVC
/// table's locator is its own; the tables of virtual base offsets have none
/// and stay addresses.
#[test]
fn virtual_bases_are_named_by_their_offset() {
    let store = fixtures::Scratch::new("vtable_names_virtual");
    let text = constructor(&store.0, "vtables.dll", "make_both");
    assert_eq!(
        vtables(&text),
        ["Both::vftable", "Both::vftable_at_0x30", "Shape::vftable"],
        "{text}"
    );
    assert!(text.contains("&g_"), "{text}");
    // Each Itanium name is an assumption, and so are Shape's own table and
    // the one of the Shape at 0x20.
    let outer = readable(&store.0, "vtables.so", "make_both");
    let address = outer
        .split("sub_")
        .skip(1)
        .map(|part| {
            part.chars()
                .take_while(char::is_ascii_hexdigit)
                .collect::<String>()
        })
        .find(|address| {
            readable(&store.0, "vtables.so", &format!("0x{address}")).contains("Both::vftable")
        })
        .expect(&outer);
    let text = readable(&store.0, "vtables.so", &format!("0x{address}"));
    let mut names: Vec<String> = assumed(&text).into_iter().map(|row| row.0).collect();
    names.sort();
    let expected = [
        "Both::vftable_4",
        "Both::vftable_at_0x10_",
        "Both::vftable_at_0x20_",
        "Shape::vftable",
    ];
    assert_eq!(names.len(), expected.len(), "{text}");
    for (name, expected) in names.iter().zip(expected) {
        assert!(name.starts_with(expected), "{name}\n{text}");
        assert!(text.contains(&format!("&{name};")), "{name}\n{text}");
    }
}

/// Without RTTI (`/GR-`, `-fno-rtti`) nothing in the image names a class.
#[test]
fn an_image_without_rtti_keeps_addresses() {
    let store = fixtures::Scratch::new("vtable_names_nortti");
    for image in ["vtables_nortti.dll", "vtables_nortti.so"] {
        for function in ["make_circle", "make_button", "make_holders"] {
            let text = text(&store.0, image, function);
            assert!(!text.contains("vftable"), "{image} {function}:\n{text}");
            assert!(
                text.contains("(uint64_t)&g_"),
                "{image} {function}:\n{text}"
            );
        }
    }
}

/// The answer lists the tables it named, and `--no-classes` names none.
#[test]
fn the_answer_lists_the_named_tables() {
    let store = fixtures::Scratch::new("vtable_names_rows");
    let image = "vtable_names/vtables.dll";
    let answer = exports::decompile(&store.0, image, "make_button", &[]);
    let rows = answer["classes"]["vtables"].as_array().expect("vtables");
    let mut named: Vec<(&str, &str, i64)> = rows
        .iter()
        .map(|row| {
            assert_eq!(row["source"], "msvc_rtti");
            assert_eq!(row["basis"], "locator");
            (
                row["class"].as_str().unwrap(),
                row["name"].as_str().unwrap(),
                row["subobject_offset"].as_i64().unwrap(),
            )
        })
        .collect();
    named.sort_unstable();
    assert_eq!(
        named,
        [
            ("Button", "Button::vftable", 0),
            ("Button", "Button::vftable_at_0x10", 0x10),
            ("Label", "Label::vftable", 0),
            ("Shape", "Shape::vftable", 0),
        ]
    );
    let answer = exports::decompile(&store.0, image, "make_button", &["--no-classes"]);
    let text = exports::body(&answer);
    assert!(!text.contains("vftable") && text.contains("&g_"), "{text}");
}

/// A `_ZTV` symbol says what a table is: neither text assumes it.
#[test]
fn a_table_with_a_symbol_is_no_assumption() {
    let store = fixtures::Scratch::new("vtable_names_symbol");
    let image = "vtable_names/registry_symbols.so";
    for more in [&[][..], &["--readable"]] {
        let text = exports::body(&exports::decompile(&store.0, image, "make_dog", more));
        assert!(text.contains("&_ZTV3Dog + 0x10"), "{text}");
        assert!(assumed(&text).is_empty(), "{text}");
    }
}
