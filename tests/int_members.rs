//! Members and pointers of integers with debug information, on
//! `tests/fixtures/int_members`. What is expected follows from `members.cpp`:
//! an `int` converts to `float` and to 32 bits by itself, an enumeration, an
//! `unsigned` and a `volatile` member do not or not alike, and what the source
//! computes unsigned wraps.

use std::path::Path;
use std::process::Command;

#[path = "common/native_fixtures.rs"]
mod fixtures;

fn zword(store: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(args)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{args:?}: {stdout}");
    stdout
}

/// The readable texts of `functions` in the DLL and in the shared object.
fn texts(test: &str, functions: &[&str]) -> Vec<(String, String)> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/int_members");
    let mut found = Vec::new();
    for (image, debug) in [("members.dll", Some("members.pdb")), ("members.so", None)] {
        let scratch = fixtures::Scratch::new(&format!("int-members-{test}-{image}"));
        let place = |name: &str| {
            let target = scratch.0.join(name);
            std::fs::copy(source.join(name), &target).unwrap();
            target.to_str().unwrap().to_owned()
        };
        let store = scratch.0.join("store");
        let image = place(image);
        let debug = debug.map(place);
        let mut load = vec!["types-load", &image];
        load.extend(debug.as_deref());
        zword(&store, &load);
        for function in functions {
            let args = [
                "decompile",
                &image,
                function,
                "--text",
                "--no-pdb",
                "--readable",
            ];
            let text = zword(&store, &args);
            let body: Vec<&str> = (text.lines())
                .filter(|line| !line.starts_with("//"))
                .collect();
            found.push(((*function).to_owned(), body.join("\n")));
        }
    }
    found
}

/// The parentheses that hold the constant and its address hide no `int`.
#[test]
fn an_int_member_beside_a_noted_constant_converts_by_itself() {
    for (function, text) in texts("float", &["rate", "whole", "kind", "level"]) {
        let wanted = match function.as_str() {
            "rate" => "((float)s->hits / (float)s->tries - 0.1f",
            // The 32 bits are zero-extended, and the whole is converted.
            "whole" => "((float)(int64_t)s->total - 0.1f",
            "kind" => "((float)(int32_t)s->buf.kind - 0.1f",
            _ => "((float)(int32_t)s->buf.level - 0.1f",
        };
        assert!(text.contains(wanted), "{function}:\n{text}");
    }
}

/// `int n = b.grow;` of a local `b`. What takes 64 bits needs the conversion,
/// and what is no `int` keeps it.
#[test]
fn an_int_member_of_a_local_is_given_as_it_is() {
    for (function, text) in texts("local", &["local", "others"]) {
        for line in text.lines() {
            let Some((target, value)) = line.trim().split_once(" = ") else {
                continue;
            };
            let bare = !value.contains("(uint32_t)") && !value.contains("(int32_t)");
            if value.ends_with(".grow;") || value.ends_with(".size;") {
                let name = target.rsplit(' ').next().unwrap();
                let wide = text.contains(&format!("uint64_t {name}"));
                assert_ne!(bare, wide, "{line}\n{text}");
            }
            if [".kind;", ".level;", ".seen;"]
                .iter()
                .any(|end| value.ends_with(end))
            {
                assert!(!bare, "{line}\n{text}");
            }
        }
        let read = match function.as_str() {
            "local" => [".grow;", ".size;", ".bits;"],
            _ => [".kind;", ".level;", ".seen;"],
        };
        for member in read {
            assert!(text.contains(member), "{function}:\n{text}");
        }
    }
}

/// `*p`, `p[1]` and `s->hits` of an `int` stored to an `int`: the product, the
/// shift and the negation of the source are of `unsigned`.
#[test]
fn what_an_int_pointer_leads_to_wraps() {
    let functions = [
        "product", "element", "shifted", "negated", "member", "square",
    ];
    for (function, text) in texts("wraps", &functions) {
        let wanted: &[&str] = match function.as_str() {
            "product" => &["g_sum = *p * 0x14a117b5u;"],
            "element" => &["g_sum = p[1] * 0x14a117b5u;"],
            "shifted" => &["g_sum = (uint32_t)*p << 7;"],
            "negated" => &["g_sum = 0u - *p;", "g_sum = -(uint32_t)*p;"],
            "member" => &["g_sum = s->hits * 0x14a117b5u;"],
            _ => &["uint32_t v1 = *p;", "g_sum = *p * (uint32_t)*p;"],
        };
        assert!(
            wanted.iter().any(|wanted| text.contains(wanted)),
            "{function}:\n{text}"
        );
    }
}
