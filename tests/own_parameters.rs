//! The parameters a header lists where registers the caller left something in
//! are named too: on `tests/fixtures/own_parameters`, built by g++ and MSVC,
//! the source beside it. The expected lists are the source's.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    image: PathBuf,
    store: PathBuf,
}

impl Fixture {
    fn of(file: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            image: Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/own_parameters")
                .join(file),
            // The store refuses redirected roots.
            store: std::env::temp_dir().canonicalize().unwrap().join(format!(
                "zword-own-parameters-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )),
        }
    }

    fn text(&self, function: &str) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .arg("decompile")
            .arg(&self.image)
            .args([function, "--text", "--no-pdb", "--store"])
            .arg(&self.store)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{function}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store);
    }
}

/// The definition line of a text.
fn header(text: &str) -> &str {
    text.lines()
        .find(|line| line.ends_with(") {") && !line.starts_with([' ', '}']))
        .unwrap_or_else(|| panic!("{text}"))
}

/// The registers it declares.
fn parameters(text: &str) -> Vec<&str> {
    let list = header(text).split_once('(').unwrap().1;
    list.trim_end_matches(") {")
        .split(", ")
        .map(|parameter| parameter.rsplit([' ', '*']).next().unwrap())
        .collect()
}

/// The parameters a header marks as doubtful.
fn marked(text: &str) -> Vec<&str> {
    let list = header(text).split_once('(').unwrap().1;
    list.trim_end_matches(") {")
        .split(", ")
        .filter(|parameter| parameter.starts_with("/*?*/ "))
        .map(|parameter| parameter.rsplit([' ', '*']).next().unwrap())
        .collect()
}

/// `void Node::visit(int)` computes a remainder in RDX and RCX on one path; on
/// the other they hold what the caller left, and the method it calls through a
/// pointer may take either. Its symbol allows `this`, `value` and the address
/// of a result: RCX is no parameter by it, and the text reads the register.
#[test]
fn a_register_past_the_symbols_parameters_that_the_text_reads_is_marked() {
    let gcc = Fixture::of("own_gcc.so");
    for (function, register) in [
        ("_ZN4Node5visitEi", "rcx"),
        ("_ZN4Node4wideEi", "rcx"),
        ("_Z10visit_freeP4Nodei", "rcx"),
    ] {
        let text = gcc.text(function);
        assert_eq!(parameters(&text), ["rdi", "rsi", "rdx", "rcx"], "{text}");
        assert!(text.contains(&format!("= {register};")), "{text}");
        assert_eq!(marked(&text), [register], "{text}");
    }
    // `void Node::unscaled(float)`: `this`, a result's address, a number.
    let text = gcc.text("_ZN4Node8unscaledEf");
    assert_eq!(
        parameters(&text),
        ["rdi", "rsi", "rdx", "rcx", "xmm0"],
        "{text}"
    );
    assert_eq!(marked(&text), ["rdx", "rcx"], "{text}");
}

/// Where the symbol leaves the register open, or there is none, it stays: a
/// static member, before whose parameters a `this` and a result's address may
/// come, a variadic function, a C function.
#[test]
fn a_register_the_symbol_leaves_open_is_not_marked() {
    let gcc = Fixture::of("own_gcc.so");
    for function in ["_ZN4Node5everyEPS_i", "_Z10visit_moreP4Nodeiz", "visit_c"] {
        let text = gcc.text(function);
        assert_eq!(parameters(&text), ["rdi", "rsi", "rdx", "rcx"], "{text}");
        assert!(marked(&text).is_empty(), "{text}");
    }
    // A structure of two registers, and a pointer.
    let text = gcc.text("_Z7pair_of4PairP4Node");
    assert_eq!(parameters(&text), ["rdi", "rsi", "rdx"], "{text}");
}

/// `static int Holder::noread(Sink *, Other *)`: its symbol reads as a
/// method's does, and RDX and RCX are left over. Nothing says that RDI is a
/// `Holder`, so the symbol's types are not placed.
#[test]
fn a_marked_register_makes_no_static_member_a_method() {
    let gcc = Fixture::of("members_gcc.so");
    for function in [
        "_ZN6Holder6noreadEP4SinkP5Other",
        "_ZN6Holder5takenEP5Otheri",
    ] {
        let text = gcc.text(function);
        let header = header(&text);
        assert_eq!(parameters(&text), ["rdi", "rsi", "rdx", "rcx"], "{text}");
        assert_eq!(marked(&text), ["rcx"], "{text}");
        for class in ["Holder*", "Holder *", "Sink", "Other"] {
            assert!(!header.contains(class), "{class}: {text}");
        }
    }
}

/// `int Shelf::looked(Other *) const`, in the vtable of `Shelf`: the
/// structure of its class stays beside a marked register.
#[test]
fn a_method_with_a_marked_register_keeps_its_class() {
    let gcc = Fixture::of("members_gcc.so");
    let text = gcc.text("_ZNK5Shelf6lookedEP5Other");
    assert!(
        header(&text).contains("(struct Class_Shelf *this "),
        "{text}"
    );
    assert!(text.contains("this->field_8;\n}"), "{text}");
    assert!(header(&text).contains("/*?*/ uint64_t rcx"), "{text}");
}

/// `float scale_of(Node *)`, whose callers ignore the number: the line above
/// the header says `void`, so the number the text shows is marked.
#[test]
fn a_number_is_marked_where_the_callers_say_void() {
    let gcc = Fixture::of("own_gcc.so");
    let text = gcc.text("_Z8scale_ofP4Node");
    assert!(text.contains("// return type: inferred void"), "{text}");
    assert!(header(&text).starts_with("/*?*/ float "), "{text}");
    assert!(text.contains("return /*?*/ "), "{text}");
}
