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

fn based() -> impl Iterator<Item = Image> {
    [
        ("based-o1.dll", "based-o1.pdb"),
        ("based-o2.dll", "based-o2.pdb"),
        ("based-o1.so", "based-o1.so"),
        ("based-o2.so", "based-o2.so"),
        ("based-os.so", "based-os.so"),
    ]
    .into_iter()
    .map(|(image, types)| Image::new("typed_based", image, types))
}

/// The types `text` declares the variables with that get what `take` and
/// `grow` return.
fn memory(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in text.lines() {
        // `e->any = (uint64_t)take(v2);`, of the variable that was.
        if let Some((_, cast)) = line.split_once(" = (")
            && let Some((kind, call)) = cast.split_once(')')
            && (call.starts_with("take(") || call.starts_with("grow("))
        {
            found.push(kind.to_owned());
            continue;
        }
        let Some((place, _)) = [" = take(", " = grow("]
            .iter()
            .find_map(|call| line.split_once(call))
        else {
            continue;
        };
        let place = place.trim();
        let name = place.rsplit([' ', '*']).next().unwrap();
        let declares = |code: &str| {
            let kind = code.trim().strip_suffix(name)?;
            kind.ends_with([' ', '*']).then(|| kind.trim().to_owned())
        };
        let kind = declares(place).or_else(|| {
            text.lines()
                .filter_map(|line| line.trim().strip_suffix(';'))
                .find_map(|code| {
                    declares(code).or_else(|| {
                        let (kind, names) = code.split_once(' ')?;
                        (kind.starts_with("uint") && names.split(", ").any(|one| one == name))
                            .then(|| kind.to_owned())
                    })
                })
        });
        found.push(kind.unwrap_or_else(|| panic!("{place} {text}")));
    }
    assert!(!found.is_empty(), "{text}");
    found.sort();
    found.dedup();
    found
}

/// The class of the member has a base without members, which is where the
/// first member is: the memory is what that one member says. g++ -O2 steps
/// through it in bytes, and there it stays a number.
#[test]
fn an_empty_base_does_not_share_the_member_memory_is_kept_in() {
    for (at, image) in based().enumerate() {
        let text = image.text("fill_ints");
        if [2, 3].contains(&at) {
            assert!(!text.contains("uint32_t *v"), "{text}");
            continue;
        }
        assert_eq!(memory(&text), ["int *"], "{text}");
        assert!(text.contains("] = "), "{text}");
        assert!(!text.contains("*(uint32_t*)("), "{text}");
    }
}

/// The name of the class has the type of a function in it, which is no
/// declarator of one: `struct Pair<int,bool (__cdecl*)(int,int)> *v1`.
#[test]
fn a_class_named_with_a_function_type_is_declared() {
    for image in based() {
        for function in ["grow_entries", "fill_entries"] {
            let text = image.text(function);
            for kind in memory(&text) {
                assert!(
                    kind == "Entry *"
                        || kind.starts_with("struct Pair<int,") && kind.ends_with('*'),
                    "{kind} {text}"
                );
            }
        }
        let text = image.text("fill_entries");
        assert!(text.contains("].second = "), "{text}");
        assert!(!text.contains(" *)v"), "{text}");
    }
}

/// A union, `void *`, two members that disagree, a store on one path and
/// memory read as numbers of another width do not say what the memory is.
#[test]
fn a_member_that_does_not_say_what_the_memory_is_gives_no_type() {
    for image in based() {
        for function in [
            "grow_both",
            "grow_any",
            "keep_apart",
            "keep_some",
            "keep_shorts",
        ] {
            let text = image.text(function);
            assert_eq!(memory(&text), ["uint64_t"], "{function} {text}");
        }
        let text = image.text("keep_shorts");
        assert_eq!(text.matches("*(uint16_t*)(").count(), 2, "{text}");
    }
}

fn newed() -> impl Iterator<Item = Image> {
    [
        ("newed-o1.dll", "newed-o1.pdb"),
        ("newed-o2.dll", "newed-o2.pdb"),
        ("newed-o1.so", "newed-o1.so"),
        ("newed-o2.so", "newed-o2.so"),
        ("newed-os.so", "newed-os.so"),
    ]
    .into_iter()
    .map(|(image, types)| Image::new("typed_newed", image, types))
}

/// How MSVC's and g++'s names of `operator new` are shown.
const NEW: [&str; 2] = ["= operator new(", "= operator_nw("];
const NEW_ARRAY: [&str; 2] = ["= operator new[](", "= operator_na("];

/// The memory is what the constructor called on it makes, also where MSVC
/// goes on with the result of the constructor, or null, and where the
/// variable had the member's value before. In g++'s images the member it is
/// stored in says it.
#[test]
fn new_memory_is_what_its_constructor_makes() {
    for (at, image) in newed().enumerate() {
        let msvc = at < 2;
        for (function, class) in [
            ("keep_part", "Part"),
            ("keep_any", "Part"),
            ("read_part", "Part"),
            ("lazy_counted", "Counted"),
        ] {
            if !msvc && function != "keep_part" {
                continue;
            }
            let text = image.text(function);
            assert!(text.contains(NEW[0]) || text.contains(NEW[1]), "{text}");
            assert!(
                text.contains(&format!("struct {class} *v1")),
                "{function} {text}"
            );
            assert!(!text.contains("uint64_t v1"), "{function} {text}");
            assert!(!text.contains(" *)v1)->"), "{function} {text}");
        }
        if msvc {
            let text = image.text("keep_any");
            assert!(text.contains("->count = 4;"), "{text}");
        }
    }
}

/// In these functions the block is used as more than the constructor makes:
/// behind a base, or as the count before the elements of an array. The size of
/// the block alone does not keep the type away.
#[test]
fn new_memory_used_as_more_than_the_constructor_makes_is_not_its_class() {
    for image in newed() {
        for (function, class, new) in [
            ("keep_tail", "Part", NEW),
            ("keep_square", "Shape", NEW),
            ("keep_ended", "Ended", NEW_ARRAY),
        ] {
            let text = image.text(function);
            let block = text
                .lines()
                .find(|line| new.iter().any(|new| line.contains(new)))
                .unwrap_or_else(|| panic!("{text}"));
            assert!(!block.contains(class), "{function} {text}");
            assert!(!text.contains("v1[1]."), "{function} {text}");
            assert!(!text.contains("v1->"), "{function} {text}");
        }
    }
}
