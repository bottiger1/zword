//! What a call returns has the type that the called function's name or the
//! place it is kept in says, and only where nothing else is said. The
//! sources are in tests/fixtures/typed_named and tests/fixtures/typed_based,
//! and what each test expects is what they declare there.

use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// An image of a fixture with its types loaded.
struct Image {
    store: std::path::PathBuf,
    id: String,
}

impl Image {
    fn new(fixture: &str, image: &str, types: &str) -> Self {
        let path = |file: &str| {
            format!(
                "{}/tests/fixtures/{fixture}/{file}",
                env!("CARGO_MANIFEST_DIR")
            )
        };
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("zword-called-{}-{next}", std::process::id());
        let store = std::env::temp_dir().canonicalize().unwrap().join(name);
        let _ = std::fs::remove_dir_all(&store);
        let mut found = Self {
            store,
            id: String::new(),
        };
        let mut arguments = vec!["types-load".to_owned(), path(image)];
        if types != image {
            arguments.push(path(types));
        }
        let loaded: serde_json::Value = serde_json::from_str(&found.run(&arguments)).unwrap();
        assert_eq!(loaded["status"], "applied", "{loaded}");
        found.id = loaded["binary_id"].as_str().unwrap().to_owned();
        found
    }

    fn run(&self, arguments: &[String]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .args(arguments)
            .arg("--store")
            .arg(&self.store)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// The readable text of `function`.
    fn text(&self, function: &str) -> String {
        let arguments = ["decompile", &self.id, function, "--text", "--readable"];
        self.run(&arguments.map(str::to_owned))
    }

    /// The first line of `function`'s definition.
    fn header(&self, function: &str) -> String {
        let text = self.text(function);
        text.lines()
            .find(|line| line.ends_with(") {") && !line.starts_with(' ') && !line.starts_with("//"))
            .unwrap_or_else(|| panic!("{text}"))
            .to_owned()
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store);
    }
}

fn named() -> impl Iterator<Item = Image> {
    ["o1", "o2"].into_iter().map(|level| {
        Image::new(
            "typed_named",
            &format!("named-{level}.dll"),
            &format!("named-{level}.pdb"),
        )
    })
}

/// Each function of a library without debug information returns what its last
/// call left in RAX, or a constant: the code alone does not say that it
/// returns anything. Its decorated name does.
#[test]
fn a_decorated_name_says_what_the_function_returns() {
    for image in named() {
        for (function, header) in [
            ("label", "const char *label("),
            ("number", "int number("),
            ("letter", "unsigned char letter("),
            ("passed", "bool passed("),
            ("mode", "enum Mode mode("),
            ("nearest", "struct Node & nearest("),
            ("Arena<char>::take", "char *Arena<char>::take("),
            ("Arena<Node>::take", "struct Node *Arena<Node>::take("),
            ("drop", "void drop("),
            // The types of the PDB itself say the same of it.
            ("stated", "struct Node *__cdecl stated("),
        ] {
            let text = image.text(function);
            let found = image.header(function);
            assert!(found.starts_with(header), "{header} {text}");
            assert!(!text.contains("return /*?*/"), "{text}");
        }
    }
}

/// What a name says is not shown over what the code does with it: a number
/// in XMM0, a structure through a hidden pointer, one function for two names
/// that return other types, and a `bool` whose text has more than AL.
#[test]
fn a_decorated_name_does_not_say_what_the_text_does_not_have() {
    for image in named() {
        let weight = image.header("weight");
        assert!(weight.contains("xmm0") || weight.starts_with("float "));
        let large = image.header("large");
        assert!(
            large.starts_with("struct Large *large(struct Large *"),
            "{large}"
        );
        let merged = image.header("merged_a");
        assert!(!merged.contains("Node *"), "{merged}");
        assert!(!merged.contains("Large *"), "{merged}");
        // `return counter(n)` through a pointer of no known type: all of
        // RAX, of which C++ makes `true` where only AL is zero.
        let ready = image.text("ready");
        let wide = ready
            .lines()
            .any(|line| line.contains("counter)(") && !line.contains("(uint8_t)"));
        assert!(!wide || !image.header("ready").starts_with("bool "));
    }
}
