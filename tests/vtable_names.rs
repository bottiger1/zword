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
        ("vtables_mingw.dll", "make_circle", &["Circle::vftable"]),
        (
            "vtables_mingw.dll",
            "make_button",
            &["Button::vftable", "Button::vftable_at_0x10"],
        ),
        (
            "vtables_mingw.dll",
            "make_holders",
            &["Holder<double>::vftable", "Holder<int>::vftable"],
        ),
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
    ] {
        let text = text(&store.0, image, function);
        assert_eq!(vtables(&text), expected, "{image} {function}:\n{text}");
        assert!(
            !text.contains("(uint64_t)&g_"),
            "{image} {function}:\n{text}"
        );
    }
}

/// Two files each have a class `Hidden` in an anonymous namespace: their
/// tables read apart, by their addresses.
#[test]
fn classes_of_one_name_are_told_apart() {
    let store = fixtures::Scratch::new("vtable_names_hidden");
    for (image, class) in [
        ("vtables.dll", "`anonymous namespace'::Hidden::vftable_"),
        (
            "vtables_mingw.dll",
            "(anonymous namespace)::Hidden::vftable_",
        ),
        ("vtables.so", "(anonymous namespace)::Hidden::vftable_"),
    ] {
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
    for image in ["vtables_mingw.dll", "vtables.so"] {
        let text = constructor(&store.0, image, "make_both");
        let names = vtables(&text);
        for class in [
            "Both::vftable_",
            "Both::vftable_at_0x10_",
            "Both::vftable_at_0x20_",
            "Shape::vftable",
        ] {
            let at = class.contains("_at_");
            assert!(
                names
                    .iter()
                    .any(|name| name.starts_with(class) && name.contains("_at_") == at),
                "{image}: {class}\n{text}"
            );
        }
        assert_eq!(names.len(), 4, "{image}:\n{text}");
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
    let image = "vtable_names/vtables.so";
    let answer = exports::decompile(&store.0, image, "make_button", &[]);
    let rows = answer["classes"]["vtables"].as_array().expect("vtables");
    let mut named: Vec<(&str, i64)> = rows
        .iter()
        .map(|row| {
            assert_eq!(row["class"], "Button");
            assert_eq!(row["source"], "itanium_rtti");
            (
                row["name"].as_str().unwrap(),
                row["subobject_offset"].as_i64().unwrap(),
            )
        })
        .collect();
    named.sort_unstable();
    assert_eq!(
        named,
        [("Button::vftable", 0), ("Button::vftable_at_0x10", 0x10)]
    );
    let answer = exports::decompile(&store.0, image, "make_button", &["--no-classes"]);
    let text = exports::body(&answer);
    assert!(!text.contains("vftable") && text.contains("&g_"), "{text}");
}
