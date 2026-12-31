//! Calls of a function that is one of several of equal code, on
//! `tests/fixtures/one_of`. The callers there say in their names which
//! function the source calls; the linker or the compiler left one address for
//! them all. A name in the text is the one of the source, or has a mark.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/one_of")
        .join(name)
}

/// A store of its own, gone with it.
struct Store(PathBuf, &'static str);

impl Store {
    fn new(image: &'static str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "zword-one-of-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        Self(
            std::env::temp_dir().canonicalize().unwrap().join(name),
            image,
        )
    }

    /// With the types of the image's debug information.
    fn typed(image: &'static str, debug: &str) -> Self {
        let store = Self::new(image);
        store.run(&["types-load", fixture(debug).to_str().unwrap()]);
        store
    }

    fn run(&self, arguments: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .args(&arguments[..1])
            .arg(fixture(self.1))
            .args(&arguments[1..])
            .arg("--store")
            .arg(&self.0)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn text(&self, function: &str, view: &[&str]) -> String {
        self.run(&[&["decompile", function, "--text"], view].concat())
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const VIEWS: [&[&str]; 2] = [&[], &["--readable"]];

fn marked(text: &str) -> bool {
    text.contains("/* or ") || text.contains("/* one of ")
}

/// The object is an `Alpha` or a `Beta`, which share nothing, and the PDB
/// lists both functions: the name is the source's. The class is no proof of
/// it, so the other name stands behind the call.
#[test]
fn the_class_of_the_object_chooses_the_name_and_the_mark_stays() {
    let store = Store::typed("one.dll", "one.pdb");
    for view in VIEWS {
        for (function, calls) in [
            ("use_alpha_sum", &["Alpha::sum(p) /* or Beta::total */"][..]),
            ("use_beta_total", &["Beta::total(p) /* or Alpha::sum */"]),
            (
                "use_held_alpha_sum",
                &["Alpha::sum(&h->alpha) /* or Beta::total */"],
            ),
            (
                "use_held_beta_total",
                &["Beta::total(&h->beta) /* or Alpha::sum */"],
            ),
            (
                "use_alpha_clear",
                &["Alpha::clear(&h->alpha) /* or Beta::reset */"],
            ),
            (
                "use_beta_reset",
                &["Beta::reset(&h->beta) /* or Alpha::clear */"],
            ),
            (
                "use_both",
                &[
                    "Alpha::sum(p) /* or Beta::total */",
                    "Beta::total(q) /* or Alpha::sum */",
                ],
            ),
            (
                "use_nested",
                &["Alpha::sum(p) /* or Beta::total */, 3) /* or none */"],
            ),
        ] {
            let text = store.text(function, view);
            for call in calls {
                assert!(text.contains(call), "{function} {view:?}\n{text}");
            }
        }
    }
}

/// `measure` casts a `struct shape *` to the `struct label *` that the function
/// it calls takes: by the class alone the call would be of the other one.
#[test]
fn a_cast_between_structures_that_begin_alike_has_the_mark() {
    for store in [
        Store::typed("names.dll", "names.pdb"),
        Store::typed("names.so", "names.so"),
    ] {
        for view in VIEWS {
            for function in ["measure", "use_shape_sum"] {
                let text = store.text(function, view);
                assert!(
                    [
                        "label_len(s) /* or shape_sum */",
                        "shape_sum(s) /* or label_len */"
                    ]
                    .iter()
                    .any(|call| text.contains(call)),
                    "{function}\n{text}"
                );
            }
        }
    }
}

/// The text without its marks, and how many there are.
fn unmarked(text: &str, mark: &str) -> (String, usize) {
    (text.replace(mark, ""), text.matches(mark).count())
}

/// A parameter, a member, a structure's tag and a variable that is called have
/// the name of one of several functions, and are none of them.
#[test]
fn only_the_function_of_the_name_has_the_mark() {
    for (image, debug) in [("names.dll", "names.pdb"), ("names.so", "names.so")] {
        let store = Store::typed(image, debug);
        for view in VIEWS {
            for function in ["with_tags", "by_usage", "calls_usage"] {
                let text = store.text(function, view);
                // The linker's choice; the source of one of a pair has it as
                // the variable's name.
                let (shown, or) = match text.contains("/* or quota */") {
                    true => ("usage", " /* or quota */"),
                    false => ("quota", " /* or usage */"),
                };
                let (bare, marks) = unmarked(&text, or);
                assert_eq!(marks, 1, "{image} {function} {view:?}\n{text}");
                let (before, _) = text.split_once(or).unwrap();
                let call = before.rfind(&format!("{shown}(")).expect(&bare);
                let arguments = &before[call + shown.len()..];
                assert!(
                    arguments.ends_with(')') && !arguments.contains(';'),
                    "{image} {function} {view:?}\n{text}"
                );
                if function == "calls_usage" {
                    // The code of the DLL calls the pointer first (`call rax`,
                    // then `call quota`), and that of the ELF image last.
                    let line = before.lines().last().unwrap();
                    let last = line.trim_start().starts_with("return ");
                    assert_eq!(last, image == "names.dll", "{view:?}\n{text}");
                }
            }
        }
    }
}

/// The address of one of several, in functions with a member of its name.
#[test]
fn a_value_has_the_mark_and_a_member_of_its_name_none() {
    let store = Store::typed("names.dll", "names.pdb");
    for view in VIEWS {
        for (function, member) in [("give", None), ("store", Some("p->usage = n;"))] {
            let text = store.text(function, view);
            let marks =
                text.matches("/* or quota */").count() + text.matches("/* or usage */").count();
            assert_eq!(marks, 1, "{function}\n{text}");
            assert!(member.is_none_or(|member| text.contains(member)), "{text}");
        }
    }
}

/// One class derives from the other or begins with it, or one function is
/// none of a class: the call may be of either.
#[test]
fn a_call_that_may_be_of_several_functions_says_so() {
    let store = Store::typed("one.dll", "one.pdb");
    for view in VIEWS {
        for function in [
            "use_inner",
            "use_derived",
            "use_derived_inner",
            "use_outer",
            "use_outer_inner",
            "use_inner_as_derived",
        ] {
            let text = store.text(function, view);
            assert!(text.contains(") /* one of 3 */"), "{function}\n{text}");
        }
        for (function, names) in [
            ("use_plain", ["Plain::plain", "plain_of"]),
            ("use_plain_of", ["Plain::plain", "plain_of"]),
            ("use_none", ["none", "takes"]),
            ("use_takes", ["none", "takes"]),
            // Its address, as a value.
            ("give_plain_of", ["Plain::plain", "plain_of"]),
            ("store_none", ["none", "takes"]),
        ] {
            let text = store.text(function, view);
            let [one, other] = names;
            assert!(
                [(one, other), (other, one)].iter().any(|(name, or)| {
                    text.lines().any(|line| {
                        (line.split_once(name))
                            .is_some_and(|(_, rest)| rest.contains(&format!(" /* or {or} */")))
                    })
                }),
                "{function}\n{text}"
            );
        }
    }
}

/// The class of the object does not tell the function: a class without members
/// begins where each other base of a class does, a caller has equal code with
/// one that takes another class, members of a union share their bytes, and an
/// array of bytes may hold an object.
#[test]
fn an_object_that_may_be_of_another_class_settles_nothing() {
    let store = Store::typed("one.dll", "one.pdb");
    for view in VIEWS {
        for function in [
            "use_mix_as_body",
            "use_body_as_mix",
            "use_alpha_only",
            "use_beta_only",
            "use_either_alpha",
            "use_either_beta",
            "use_worth",
            "use_value",
        ] {
            let text = store.text(function, view);
            assert!(text.contains(") /* or "), "{function}\n{text}");
        }
    }
}

/// `Box<int>::bytes` and `Box<float>::bytes`, and two overloads of `put`, have
/// one name for a reader.
#[test]
fn one_name_with_other_types_has_no_mark() {
    for store in [
        Store::typed("one.dll", "one.pdb"),
        Store::typed("one.so", "one.so"),
    ] {
        for view in VIEWS {
            for function in ["use_box_int", "use_box_float", "use_put_int"] {
                let text = store.text(function, view);
                assert!(!marked(&text), "{function}\n{text}");
            }
        }
    }
}

/// gold merges the same functions. Nothing says that DWARF lists all of them,
/// so the class of the object settles nothing, and each call has a mark.
#[test]
fn a_merged_function_of_an_elf_image_has_the_mark() {
    for typed in [true, false] {
        let store = match typed {
            true => Store::typed("one.so", "one.so"),
            false => Store::new("one.so"),
        };
        for (function, names) in [
            ("use_alpha_sum", ["Alpha::sum", "Beta::total"]),
            ("use_beta_total", ["Alpha::sum", "Beta::total"]),
            ("use_alpha_clear", ["Alpha::clear", "Beta::reset"]),
            ("use_plain", ["Plain::plain", "plain_of"]),
            ("use_none", ["none", "takes"]),
        ] {
            let text = store.text(function, &["--readable"]);
            let [one, other] = names.map(|name| {
                text.contains(&format!("{name}(")) && !text.contains(&format!("/* or {name} */"))
            });
            assert!(one != other && marked(&text), "{function} {typed}\n{text}");
        }
    }
}

/// `Timer::current` is an alias of `Clock::now` in the symbol table.
#[test]
fn a_call_of_an_alias_names_the_other_function_too() {
    let store = Store::new("alias.so");
    for view in VIEWS {
        for (function, names) in [
            ("use_now", ["Clock::now", "Timer::current"]),
            ("use_current", ["Clock::now", "Timer::current"]),
            ("use_stop", ["Clock::stop", "Timer::halt"]),
            ("use_halt", ["Clock::stop", "Timer::halt"]),
        ] {
            let text = store.text(function, view);
            let [one, other] = names;
            assert!(text.contains(one) && text.contains(other), "{text}");
            assert_eq!(text.matches("/* or ").count(), 1, "{function}\n{text}");
        }
        // The function says it itself, and both names find it.
        for name in ["Clock::now", "Timer::current"] {
            let text = store.text(name, view);
            assert!(
                text.contains("// name: one of Clock::now, Timer::current ("),
                "{name}\n{text}"
            );
        }
    }
}
