//! C++ class recovery through the `zword` CLI on real compiler output:
//! `tests/fixtures/classes/hier.cpp` built by GCC (ELF), clang with the
//! MSVC ABI (PE), clang for arm64 macOS (Mach-O) and MinGW GCC (PE with
//! Itanium RTTI); see `build.sh` there.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

#[path = "common/native_fixtures.rs"]
mod fixtures;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/classes")
        .join(name)
}

fn zword(store: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .args(args)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{args:?} failed: {stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    // A sweep replaces a worker process that died and still succeeds.
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(!log.contains("overflowed its stack"), "{args:?}: {log}");
    serde_json::from_str(stdout.trim())
        .unwrap_or_else(|error| panic!("{args:?} printed invalid JSON ({error}): {stdout}"))
}

const CLASSES: [&str; 14] = [
    "Animal",
    "Base",
    "Box<double>",
    "Box<int>",
    "Circle",
    "Diamond",
    "Dog",
    "Left",
    "Named",
    "Printable",
    "Right",
    "Shape",
    "Square",
    "Widget",
];

fn names(answer: &Value) -> Vec<String> {
    answer["classes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_owned())
        .collect()
}

fn bases(answer: &Value) -> Vec<(String, i64, bool)> {
    answer["class"]["bases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|base| base["direct"] == true)
        .map(|base| {
            (
                base["name"].as_str().unwrap().to_owned(),
                base["offset"].as_i64().unwrap(),
                base["virtual"].as_bool().unwrap(),
            )
        })
        .collect()
}

/// A PE from the fuzzer (minimised from `hier-msvc-O0.exe`) whose image
/// base plus a pseudo-relocation RVA does not fit in 64 bits: reading the
/// MinGW pseudo-relocations overflowed. The answer may be anything but a
/// panic.
#[test]
fn classes_of_a_pe_whose_base_plus_rva_overflows() {
    let scratch = fixtures::Scratch::new("classes-fuzz");
    let store = scratch.0.join("store");
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/fuzz/mingw-pseudo-reloc-base-overflow.bin");
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .arg("classes")
        .arg(&path)
        .arg("--store")
        .arg(&store)
        .output()
        .expect("running zword");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert_ne!(output.status.code(), Some(101), "{stderr}");
}

#[test]
fn classes_bases_and_vtables_are_recovered_for_every_abi() {
    let scratch = fixtures::Scratch::new("classes-cli");
    let store = scratch.0.join("store");
    for (file, abi) in [
        ("hier-gcc-O2", "itanium"),
        ("hier-macho-O2.dylib", "itanium"),
        ("hier-mingw-O2.exe", "itanium"),
        ("hier-msvc-O0.exe", "msvc"),
    ] {
        let path = fixture(file);
        let path = path.to_str().unwrap();
        let list = zword(&store, &["classes", path, "--limit", "100"]);
        assert_eq!(list["abi"], abi, "{file}: {list}");
        let found = names(&list);
        for class in CLASSES {
            assert!(
                found.iter().any(|name| name == class),
                "{file}: {class} in {found:?}"
            );
        }
        let dog = zword(&store, &["class", path, "Dog"]);
        assert_eq!(
            bases(&dog),
            vec![("Animal".to_owned(), 0, false)],
            "{file}: {dog}"
        );
        assert!(
            !dog["class"]["vtables"][0]["slots"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{file}: {dog}"
        );
        let widget = zword(&store, &["class", path, "Widget"]);
        let widget_bases = bases(&widget);
        assert_eq!(widget_bases.len(), 2, "{file}: {widget}");
        assert_eq!(widget_bases[0], ("Named".to_owned(), 0, false), "{file}");
        assert_eq!(widget_bases[1].0, "Printable", "{file}");
        assert_eq!(widget_bases[1].1, 16, "{file}");
        assert_eq!(
            widget["class"]["vtables"].as_array().unwrap().len(),
            2,
            "{file}: {widget}"
        );
        let left = zword(&store, &["class", path, "Left"]);
        let left_bases = bases(&left);
        assert_eq!(left_bases.len(), 1, "{file}: {left}");
        assert_eq!(left_bases[0].0, "Base");
        assert!(left_bases[0].2, "{file}: virtual base: {left}");
        let diamond = zword(&store, &["class", path, "Diamond"]);
        let diamond_bases: Vec<String> = bases(&diamond).into_iter().map(|b| b.0).collect();
        assert!(
            diamond_bases.contains(&"Left".to_owned()),
            "{file}: {diamond}"
        );
        assert!(
            diamond_bases.contains(&"Right".to_owned()),
            "{file}: {diamond}"
        );
        let missing = zword(&store, &["class", path, "NoSuchClass"]);
        assert_eq!(missing["status"], "not_found");
    }
}

#[test]
fn virtual_calls_are_named_in_decompile_callees_and_callers() {
    let scratch = fixtures::Scratch::new("classes-calls");
    let store = scratch.0.join("store");
    let path = fixture("hier-gcc-O2");
    let path = path.to_str().unwrap();
    let answer = zword(&store, &["decompile", path, "use_animal"]);
    assert_eq!(answer["address"], "0x3230", "{answer}");
    let text = answer["pseudocode"].as_str().unwrap();
    assert!(
        text.contains("uint32_t use_animal(Animal const* rdi)"),
        "{text}"
    );
    assert_eq!(answer["analysis_status"], "partial", "{answer}");
    // The source is `int use_animal(const Animal *a)`: the parameter type is
    // the symbol's, its register is inferred, and the returns (`add eax, ebp`)
    // show a 32-bit result whose signedness nothing here proves.
    assert_eq!(
        answer["classes"]["signature"],
        serde_json::json!({
            "basis": "mangled_symbol",
            "symbol": "use_animal(Animal const*)",
            "parameters": [{"parameter": 1, "location": "rdi", "type": "Animal const*"}],
            "inferred_placement": true,
            "return_type": {
                "type": "uint32_t",
                "basis": "every_return_zero_extends_32_bits",
                "signedness": "unresolved",
            },
        }),
        "{answer}"
    );
    // The object's class is only the parameter's static type and Dog
    // overrides both slots: the calls stay indirect, and the lines say
    // which slot of the static type they call and that it is overridden.
    for name in ["Animal::describe", "Animal::speak"] {
        assert!(!text.contains(&format!("{name}(")), "{text}");
        let line = text.lines().find(|line| line.contains(name)).unwrap();
        assert!(
            line.contains(&format!("// virtual: {name}, overridden in Dog")),
            "{line}"
        );
    }
    let calls = answer["classes"]["virtual_calls"].as_array().unwrap();
    assert_eq!(calls.len(), 2, "{answer}");
    assert!(calls.iter().all(|call| call["inferred"] == true));
    assert!(calls.iter().all(|call| call["basis"] == "parameter_type"));
    let describe = calls.iter().find(|call| call["slot"] == 5).unwrap();
    assert_eq!(describe["class"], "Animal");
    assert_eq!(describe["overriders"][0]["class"], "Dog", "{describe}");
    let plain = zword(&store, &["decompile", path, "use_animal", "--no-classes"]);
    assert!(plain.get("classes").is_none());
    assert!(!plain["pseudocode"].as_str().unwrap().contains("Animal::"));
    assert!(
        plain["pseudocode"]
            .as_str()
            .unwrap()
            .contains("uint64_t use_animal(uint64_t *rdi)"),
        "{plain}"
    );
    let evidence = zword(&store, &["decompile", path, "use_animal", "--evidence"]);
    let header = evidence["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| {
            line["text"]
                .as_str()
                .is_some_and(|text| text.contains("use_animal("))
        })
        .unwrap();
    assert_eq!(header["text"], "uint64_t use_animal(uint64_t *rdi) {");
    assert_eq!(
        header["class_text"],
        "uint32_t use_animal(Animal const* rdi) {"
    );
    let callees = zword(&store, &["callees", path, "use_animal"]);
    assert_eq!(
        callees["virtual_callees"]["calls"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "{callees}"
    );
    let callers = zword(&store, &["callers", path, "_ZNK6Animal8describeEi"]);
    let rows = callers["virtual_callers"]["callers"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|row| row["function"]["name"] == "use_animal"),
        "{callers}"
    );

    let matches = zword(&store, &["find-function", path, "use_animal"]);
    assert_eq!(matches["total"], 2, "{matches}");
    // With no time the first call still analyses six functions, and its note
    // starts with how far it got. The second one gets to the end.
    let slow = scratch.0.join("slow");
    zword(&slow, &["classes", path]);
    let ask = || {
        let subject = "_ZNK6Animal8describeEi";
        zword(&slow, &["callers", path, subject, "--budget-ms", "0"])
    };
    let first = ask();
    assert_eq!(first["status"], "partial", "{first}");
    assert_eq!(first["virtual_callers"]["status"], "partial", "{first}");
    assert_eq!(first["virtual_callers"]["candidates_searched"], 6);
    let note = first["note"].as_str().unwrap();
    assert!(note.starts_with("Not finished: "), "{first}");
    assert!(note.contains("after 6 of the 8 functions"), "{first}");
    let last = ask();
    assert_eq!(last["virtual_callers"], callers["virtual_callers"]);
    for subject in ["_Z10use_animalPK6Animal@plt", "0x3140"] {
        let thunk = zword(&store, &["decompile", path, subject]);
        assert_eq!(thunk["address"], "0x3140", "{thunk}");
        assert_eq!(thunk["status"], "complete", "{thunk}");
    }
    let destructor = zword(&store, &["decompile", path, "Dog::~Dog"]);
    assert_eq!(destructor["status"], "ambiguous", "{destructor}");
}

/// The declaration `decompile` shows for `name`, and `classes.signature`.
fn declaration(store: &Path, path: &str, name: &str) -> (String, Value) {
    let answer = zword(store, &["decompile", path, name]);
    let text = answer["pseudocode"].as_str().unwrap();
    let header = text
        .lines()
        .find(|line| line.ends_with(") {") && !line.starts_with(' '))
        .unwrap_or_else(|| panic!("no declaration for {name}: {text}"));
    (header.to_owned(), answer["classes"]["signature"].clone())
}

/// Declarations against the authored source `tests/fixtures/classes/hier.cpp`.
/// The symbol gives parameter types; a result is narrowed only where every
/// return shows a zero-extended 32-bit value, and is never given a sign.
#[test]
fn declarations_take_parameter_types_from_the_own_symbol() {
    let scratch = fixtures::Scratch::new("classes-declarations");
    let store = scratch.0.join("store");
    // (symbol, System V x86-64 declaration, AArch64 Mach-O declaration)
    let typed = [
        // NOINLINE int use_animal(const Animal *a)
        (
            "_Z10use_animalPK6Animal",
            "uint32_t use_animal(Animal const* rdi) {",
            "uint32_t use_animal(Animal const* x0) {",
        ),
        // NOINLINE int make_and_use_dog(int k)
        (
            "_Z16make_and_use_dogi",
            "uint32_t make_and_use_dog(int rdi) {",
            "uint32_t make_and_use_dog(int x0) {",
        ),
        // NOINLINE void drop(Shape *s)
        (
            "_Z4dropP5Shape",
            "/*?*/ void drop(Shape* rdi) {",
            "void drop(Shape* x0) {",
        ),
        // NOINLINE int use_base(const Base *b): the result is a virtual
        // call's, whose width the returns do not show; under System V the
        // function hands on its whole result (`auto`).
        (
            "_Z8use_basePK4Base",
            "/*?*/ auto use_base(Base const* rdi) {",
            "uint64_t use_base(Base const* x0) {",
        ),
        // virtual int Animal::describe(int k) const
        (
            "_ZNK6Animal8describeEi",
            "uint32_t Animal::describe(Animal const* rdi, int rsi) {",
            "uint32_t Animal::describe(Animal const* x0, int x1) {",
        ),
        // void *operator new(zw_size n)
        (
            "_Znwm",
            "uint64_t operator_nw(unsigned long rdi) {",
            "uint64_t operator_nw(unsigned long x0) {",
        ),
    ];
    for (fixture_name, column) in [("hier-gcc-O2", 0), ("hier-macho-O2.dylib", 1)] {
        let path = fixture(fixture_name);
        let path = path.to_str().unwrap();
        for (symbol, sysv, aarch64) in typed {
            let name = if column == 0 {
                symbol.to_owned()
            } else {
                format!("_{symbol}")
            };
            let (header, signature) = declaration(&store, path, &name);
            assert_eq!(header, [sysv, aarch64][column], "{fixture_name} {symbol}");
            assert_eq!(signature["basis"], "mangled_symbol", "{signature}");
            assert_eq!(signature["inferred_placement"], true, "{signature}");
            let narrowed = header.starts_with("uint32_t ");
            let returned = &signature["return_type"];
            if narrowed {
                assert_eq!(returned["signedness"], "unresolved", "{signature}");
            } else if header.starts_with("uint64_t ") {
                assert_eq!(returned, "unresolved", "{signature}");
            } else {
                assert_eq!(returned, "not_typed_by_symbol", "{signature}");
            }
            // The stored text is what it was.
            let plain = zword(&store, &["decompile", path, &name, "--no-classes"]);
            assert!(plain.get("classes").is_none(), "{plain}");
            assert!(
                !plain["pseudocode"].as_str().unwrap().contains(&header),
                "{plain}"
            );
        }
        // The body never reads the object. In the ELF image the symbol says
        // that the function takes one all the same: a `const` member
        // function has no static form. The Mach-O image has the convention
        // of another system, whose symbols the counts do not use.
        // virtual int Animal::speak() const { return 1; }
        let speak = if column == 0 {
            "_ZNK6Animal5speakEv"
        } else {
            "__ZNK6Animal5speakEv"
        };
        let (header, signature) = declaration(&store, path, speak);
        if column == 0 {
            assert_eq!(header, "uint64_t Animal::speak(Animal const* rdi) {");
            assert!(!signature.is_null(), "{fixture_name}");
        } else {
            assert_eq!(header, "uint64_t Animal::speak() {", "{fixture_name}");
            assert!(signature.is_null(), "{signature}");
        }
    }
    // A deleting destructor is a member function: its object comes first.
    // It has no result (a destructor under the x86-64 Itanium ABI of a
    // glibc image, and its tail call is one of `operator delete`).
    let path = fixture("hier-gcc-O2");
    let (header, signature) = declaration(&store, path.to_str().unwrap(), "_ZN3DogD0Ev");
    assert_eq!(header, "void Dog::~Dog(Dog* rdi) {");
    assert_eq!(
        signature["parameters"],
        serde_json::json!([{
            "parameter": 1,
            "location": "rdi",
            "type": "Dog*",
            "implicit_object": true,
        }])
    );
}

fn write_msvc_driver(path: &Path, code: &[u8]) {
    let mut image = std::fs::read(fixture("hier-msvc-O0.exe")).unwrap();
    // Substitute the large driver function at 0x140001210. The checked
    // fixture's original RTTI, vtables and slot functions remain intact.
    image[0x610..0x610 + code.len()].copy_from_slice(code);
    std::fs::write(path, image).unwrap();
}

#[test]
fn msvc_virtual_calls_require_the_reaching_vptr_store() {
    let scratch = fixtures::Scratch::new("classes-msvc-reaching-vptr");
    let store = scratch.0.join("store");
    let path = scratch.0.join("reaching-vptr.exe");
    let code = [
        0x48, 0x81, 0xec, 0x08, 0x01, 0x00, 0x00, // sub rsp, 0x108
        0x45, 0x85, 0xc0, 0x75, 0x22, // if r8d != 0, take the second case
        0x48, 0x8d, 0x05, 0x15, 0x14, 0x00, 0x00, // lea rax, [Animal vtable]
        0x48, 0x89, 0x01, // mov [rcx], rax
        0x48, 0x8d, 0x15, 0xeb, 0x0d, 0x00, 0x00, // lea rdx, [Dog vtable]
        0x48, 0x89, 0x51, 0x08, // mov [rcx + 8], rdx (disjoint)
        0x48, 0x8b, 0x01, 0xff, 0x10, // call slot 0 of [rcx]
        0x48, 0x81, 0xc4, 0x08, 0x01, 0x00, 0x00, 0xc3, // return
        0x85, 0xd2, 0x74, 0x0c, // if edx == 0, take the Dog branch
        0x48, 0x8d, 0x05, 0xef, 0x13, 0x00, 0x00, // lea rax, [Animal vtable]
        0x48, 0x89, 0x01, 0xeb, 0x0a, // mov [rcx], rax; jump to join
        0x48, 0x8d, 0x05, 0xc3, 0x0d, 0x00, 0x00, // lea rax, [Dog vtable]
        0x48, 0x89, 0x01, // mov [rcx], rax
        0x48, 0x8b, 0x01, 0xff, 0x10, // call slot 0 of [rcx] at the join
        0x48, 0x81, 0xc4, 0x08, 0x01, 0x00, 0x00, 0xc3, // return
    ];
    write_msvc_driver(&path, &code);

    let answer = zword(
        &store,
        &["decompile", path.to_str().unwrap(), "0x140001210"],
    );
    let classes = &answer["classes"];
    let calls = classes["virtual_calls"].as_array().unwrap();
    assert_eq!(calls.len(), 1, "{classes}");
    assert_eq!(calls[0]["site"], "0x140001234", "{classes}");
    assert_eq!(calls[0]["class"], "Animal", "{classes}");
    assert_eq!(calls[0]["basis"], "vtable_store", "{classes}");
    assert_eq!(calls[0]["evidence"], "0x140001223", "{classes}");
    assert_eq!(calls[0]["target"], "0x140001c10", "{classes}");
    assert_eq!(calls[0]["inferred"], true, "{classes}");
    assert_eq!(
        classes["unresolved"],
        serde_json::json!([{"site": "0x14000125b", "slot": 0}]),
        "{classes}"
    );
}

#[test]
fn msvc_checked_direct_call_does_not_count_as_virtual_dispatch() {
    let scratch = fixtures::Scratch::new("classes-msvc-checked-call");
    let store = scratch.0.join("store");
    let path = scratch.0.join("checked-direct.exe");
    // A checked direct call like those in Shell32's DllGetClassObject. RAX
    // carries a vtable-derived address in both paths, while only the
    // indirect branch uses the register value as the call target.
    let code = [
        0x48, 0x81, 0xec, 0x08, 0x01, 0x00, 0x00, // sub rsp, 0x108
        0x48, 0x8b, 0x01, 0x48, 0x8b, 0x00, // mov rax, [[rcx]]
        0x48, 0x8d, 0x15, 0xec, 0x09, 0x00, 0x00, // lea rdx, [Animal::slot_0]
        0x48, 0x39, 0xd0, 0x75, 0x07, // cmp rax, rdx; jne indirect
        0xe8, 0xe2, 0x09, 0x00, 0x00, 0xeb, 0x02, // call Animal::slot_0; jmp done
        0xff, 0xd0, // call rax
        0x48, 0x81, 0xc4, 0x08, 0x01, 0x00, 0x00, 0xc3, // return
    ];
    write_msvc_driver(&path, &code);

    let answer = zword(
        &store,
        &["decompile", path.to_str().unwrap(), "0x140001210"],
    );
    assert_eq!(answer["classes"]["virtual_calls"], serde_json::json!([]));
    assert_eq!(
        answer["classes"]["unresolved"],
        serde_json::json!([{"site": "0x140001230", "slot": 0}]),
        "{answer}"
    );
}

#[test]
fn msvc_constructor_receiver_survives_a_private_stack_spill() {
    let scratch = fixtures::Scratch::new("classes-msvc-constructor");
    let store = scratch.0.join("store");
    let path = fixture("hier-msvc-O0.exe");
    let path = path.to_str().unwrap();
    // Class inspection indexes references and discovers constructor stores
    // on this stripped PE. A cold decompile need not build that index.
    let dog = zword(&store, &["class", path, "Dog"]);
    assert!(
        dog["class"]["constructors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|constructor| {
                constructor["address"] == "0x140001690" && constructor["source"] == "vtable_store"
            }),
        "{dog}"
    );
    // make_and_use_dog in the original compiler output. The constructor
    // takes RCX at 0x1400011cc. The function saves and reloads that pointer
    // from its own frame before calling slot 5, and then loads it again
    // after the indirect call, which may have changed object memory: the
    // second call is named from the class it was built with, as a static
    // type.
    let answer = zword(&store, &["decompile", path, "0x1400011a0"]);
    let classes = &answer["classes"];
    let calls = classes["virtual_calls"].as_array().unwrap();
    assert_eq!(calls.len(), 2, "{classes}");
    assert_eq!(calls[0]["site"], "0x1400011e7", "{classes}");
    assert_eq!(calls[0]["slot"], 5, "{classes}");
    assert_eq!(calls[0]["class"], "Dog", "{classes}");
    assert_eq!(calls[0]["basis"], "constructor", "{classes}");
    assert_eq!(calls[0]["constructor"], "0x140001690", "{classes}");
    assert_eq!(calls[0]["evidence"], "0x1400011cc", "{classes}");
    assert_eq!(calls[0]["target"], "0x140001a20", "{classes}");
    assert_eq!(calls[1]["site"], "0x1400011fe", "{classes}");
    assert_eq!(calls[1]["slot"], 4, "{classes}");
    assert_eq!(calls[1]["class"], "Dog", "{classes}");
    assert_eq!(calls[1]["basis"], "constructed", "{classes}");
    assert_eq!(calls[1]["dynamic"], false, "{classes}");
    assert!(classes["unresolved"].is_null(), "{classes}");
}

#[test]
fn msvc_virtual_calls_use_a_qualified_receiver_parameter_type() {
    let scratch = fixtures::Scratch::new("classes-msvc-typed-receiver");
    let store = scratch.0.join("store");
    let path = fixture("hier-msvc-O0.exe");
    let path = path.to_str().unwrap();
    let entry = "0x140001120";
    let apply = |signature| {
        let answer = zword(
            &store,
            &[
                "types-apply",
                path,
                "--address",
                entry,
                "--signature",
                signature,
            ],
        );
        assert_eq!(answer["status"], "applied", "{answer}");
        zword(&store, &["decompile", path, entry])
    };
    let typed = apply("int use_animal(struct Animal const * const a)");
    let calls = typed["classes"]["virtual_calls"].as_array().unwrap();
    assert_eq!(calls.len(), 2, "{typed}");
    for (call, (site, target)) in calls.iter().zip([
        ("0x140001136", "0x140001c30"),
        ("0x140001145", "0x140001c10"),
    ]) {
        assert_eq!(call["site"], site, "{call}");
        assert_eq!(call["target"], target, "{call}");
        assert_eq!(call["class"], "Animal", "{call}");
        assert_eq!(call["type"], "const struct Animal *const", "{call}");
        assert_eq!(call["parameter"], 1, "{call}");
        assert_eq!(call["basis"], "applied_type", "{call}");
        assert_eq!(call["dynamic"], false, "{call}");
        assert_eq!(call["overriders"][0]["class"], "Dog", "{call}");
    }

    let ambiguous = apply("int use_animal(struct Animal **a)");
    assert_eq!(ambiguous["classes"]["virtual_calls"], serde_json::json!([]));
    assert_eq!(
        ambiguous["classes"]["unresolved"],
        serde_json::json!([
            {"site": "0x140001136", "slot": 5},
            {"site": "0x140001145", "slot": 0},
        ])
    );
}

/// The class model and the virtual-call records a process stores give a
/// later process the same answers, and a damaged or deleted store copy is
/// rebuilt with the same answers.
#[test]
fn stored_class_models_answer_as_built_ones() {
    let scratch = fixtures::Scratch::new("classes-persist");
    let store = scratch.0.join("store");
    let path = fixture("hier-gcc-O2");
    let path = path.to_str().unwrap();
    let calls: [&[&str]; 5] = [
        &["decompile", path, "use_animal"],
        &["decompile", path, "use_animal", "--detail", "full"],
        &["callees", path, "use_animal"],
        &["callers", path, "_ZNK6Animal8describeEi"],
        &["classes", path, "--detail", "full", "--limit", "100"],
    ];
    let run = || -> Vec<Value> {
        calls
            .iter()
            .map(|args| {
                let mut answer = zword(&store, args);
                // Reports how this call prepared, not what it found.
                if let Some(object) = answer.as_object_mut() {
                    object.remove("input");
                }
                answer
            })
            .collect()
    };
    let built = run();
    let directory = std::fs::read_dir(store.join("objects"))
        .unwrap()
        .flatten()
        .flat_map(|prefix| std::fs::read_dir(prefix.path()).unwrap().flatten())
        .map(|object| object.path().join("classes").join("v1"))
        .find(|path| path.is_dir())
        .expect("the class model is stored");
    let models: Vec<_> = std::fs::read_dir(&directory)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("model-"))
        .map(|entry| entry.path())
        .collect();
    assert!(!models.is_empty());
    assert!(
        std::fs::read_dir(directory.join("calls"))
            .unwrap()
            .next()
            .is_some()
    );
    assert_eq!(run(), built, "answers from the stored model");
    for model in &models {
        let mut bytes = std::fs::read(model).unwrap();
        bytes[20] ^= 0x20;
        std::fs::write(model, bytes).unwrap();
    }
    assert_eq!(run(), built, "answers after a damaged model");
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(run(), built, "answers after the stored copies were deleted");
}

/// The first answer of a store, before any index is there, is the one the
/// same call gets again.
#[test]
fn the_first_answer_of_a_store_is_the_second() {
    let path = fixture("hier-gcc-O2");
    let call = ["decompile", path.to_str().unwrap(), "0x3230"];
    let views: [&[&str]; 5] = [
        &[],
        &["--readable"],
        &["--no-classes"],
        &["--detail", "full"],
        &["--budget-ms", "60000"],
    ];
    for view in views {
        let scratch = fixtures::Scratch::new(&format!("classes-first{}", view.concat()));
        let store = scratch.0.join("store");
        let run = || {
            let mut answer = zword(&store, &[&call, view].concat());
            // How this call came to the answer.
            for key in ["input", "prepared"] {
                answer.as_object_mut().unwrap().remove(key);
            }
            for key in ["graph", "decompilation"] {
                if let Some(artifact) = answer[key].as_object_mut() {
                    artifact.remove("cached");
                }
            }
            answer
        };
        let first = run();
        assert!(first["function"]["name"].is_string(), "{view:?}: {first}");
        assert_eq!(first, run(), "{view:?}");
    }
}

/// The default budget waits for the indexes the class layer needs, also when
/// it is used up. A budget of the caller does not: the text comes without
/// the layer, and says so.
#[test]
fn the_default_budget_waits_for_the_class_layer() {
    use zword::onecall::{self, Budget, DecompileOptions, Session, Subject, Tool};

    let scratch = fixtures::Scratch::new("classes-budget");
    let answer = |name: &str, budget: Budget| {
        let root = scratch.0.join(name);
        let snapshot =
            zword::store::snapshot_input(&fixture("hier-gcc-O2"), &root, 1 << 20).unwrap();
        let open = || {
            let image = zword::lookup::open_image(&snapshot.path, |path| {
                zword::native_view::ImageSource::resolve_in_store(&root, path)
            })?;
            Ok((snapshot.path.clone(), image))
        };
        let mut session = Session::new(&root, &snapshot.binary_id, &open);
        session.budget = budget;
        session.index_layers.set(true);
        let options = DecompileOptions {
            tables_first: true,
            ..DecompileOptions::default()
        };
        let answer = onecall::decompile(&session, &Subject::Address(0x3230), options).unwrap();
        let whole = |answer| answer;
        zword::classes::present::finish(&session, Tool::Decompile, true, false, answer, whole)
    };
    // In this order: the process keeps the model that the second builds.
    let bounded = answer("bounded", Budget::new(Some(0)));
    assert!(bounded["pseudocode"].is_string(), "{bounded}");
    assert_eq!(bounded["classes"]["status"], "preparing", "{bounded}");
    let used_up = Budget::new(None).after(onecall::DEFAULT_BUDGET_MS);
    let spent = answer("spent", used_up);
    assert!(spent["classes"]["status"].is_null(), "{spent}");
    assert_eq!(spent["classes"]["applied"], true, "{spent}");
}

/// Corrupted copies of every fixture: the class tools and a decompile
/// answer or fail cleanly, never panic.
#[test]
fn corrupted_rtti_never_panics() {
    let scratch = fixtures::Scratch::new("classes-hostile");
    let store = scratch.0.join("store");
    let inputs = scratch.0.join("inputs");
    std::fs::create_dir_all(&inputs).unwrap();
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    for file in [
        "hier-gcc-O2",
        "hier-macho-O2.dylib",
        "hier-mingw-O2.exe",
        "hier-msvc-O0.exe",
    ] {
        let original = std::fs::read(fixture(file)).unwrap();
        for round in 0..6 {
            let mut bytes = original.clone();
            // Damage the RTTI data (within 4 KiB of the type names): random
            // words, some all-ones. Code and headers are left alone: a
            // damaged code section can stall the reference scan, which is
            // not what this test is about.
            let anchor = [&b"6Animal"[..], b"AUAnimal"]
                .iter()
                .find_map(|name| bytes.windows(name.len()).position(|w| w == *name))
                .expect("type name in fixture");
            let low = anchor.saturating_sub(2048).max(512);
            let high = (anchor + 2048).min(bytes.len() - 8);
            for _ in 0..64 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let at = low + (seed as usize) % (high - low);
                let value = if round % 2 == 0 { seed } else { u64::MAX };
                bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
            }
            let path = inputs.join(format!("{round}-{file}"));
            std::fs::write(&path, &bytes).unwrap();
            for args in [
                vec!["classes", path.to_str().unwrap()],
                vec!["class", path.to_str().unwrap(), "Dog"],
                vec!["class", path.to_str().unwrap(), "0x10"],
            ] {
                let output = Command::new(env!("CARGO_BIN_EXE_zword"))
                    .args(&args)
                    .arg("--store")
                    .arg(&store)
                    .output()
                    .expect("running zword");
                assert_ne!(
                    output.status.code(),
                    Some(101),
                    "{args:?} panicked: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
    }
}

/// A type the user states for `this` of a method is kept: the class layer
/// neither retypes the parameter nor rewrites its accesses, and says so.
#[test]
fn a_stated_type_of_this_is_kept() {
    let scratch = fixtures::Scratch::new("classes-stated-this");
    let store = scratch.0.join("store");
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/this_classes/shapes-tables.so");
    let path = path.to_str().unwrap();
    // Dog::weight, which its vtable holds: `legs * 9`.
    let weight = "0x1c90";
    let plain = zword(&store, &["decompile", path, weight]);
    let text = plain["pseudocode"].as_str().unwrap();
    assert!(text.contains("struct Class_Dog *this"), "{text}");
    let defined = zword(
        &store,
        &[
            "types-define",
            path,
            "--c",
            "struct pet { void *table; int legs; };",
        ],
    );
    assert_eq!(defined["status"], "applied", "{defined}");
    let applied = zword(
        &store,
        &[
            "types-apply",
            path,
            "--address",
            weight,
            "--variable",
            "rdi",
            "--type",
            "struct pet *",
        ],
    );
    assert_eq!(applied["status"], "applied", "{applied}");
    let typed = zword(&store, &["decompile", path, weight]);
    let text = typed["pseudocode"].as_str().unwrap();
    // The types layer names the member; the declaration keeps its width,
    // and the class layer's finding stays a note.
    assert!(
        text.contains("(uint64_t rdi /* this: Dog (proven"),
        "{text}"
    );
    assert!(text.contains("((struct pet *)rdi)->legs"), "{text}");
    assert!(!text.contains("Class_Dog"), "{text}");
    assert!(!text.contains("this->"), "{text}");
}

/// Against `tests/fixtures/sret_static/sret.cpp`: a static member function
/// that returns a class in memory has as many locations as its symbol has
/// parameters plus one, as a member function does, and its first location
/// is the result's address. One whose returns show that location behind a
/// cast does not get the class as its object, also when its caller ignores
/// RAX (the function moves the address to RAX for its return alone, so it
/// keeps its result); member functions still do, one that returns its
/// second location among them.
#[test]
fn a_static_member_returning_a_class_in_memory_has_no_object() {
    let scratch = fixtures::Scratch::new("classes-sret-static");
    let store = scratch.0.join("store");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sret_static/sret.so");
    let path = path.to_str().unwrap();
    // static Triple Box::make(int): `return (uint64_t)rdi;`
    let (header, signature) = declaration(&store, path, "_ZN3Box4makeEi");
    assert!(header.starts_with("uint64_t Box::make("), "{header}");
    assert!(!header.contains("Box*"), "{header}");
    assert!(signature.is_null(), "{signature}");
    // static Triple Box::build(int), hidden, its caller ignores RAX.
    let (header, signature) = declaration(&store, path, "0x18f0");
    assert!(header.starts_with("uint64_t Box::build("), "{header}");
    assert!(!header.contains("Box*"), "{header}");
    assert!(signature.is_null(), "{signature}");
    for (name, expected) in [
        ("_ZN3Box3getEv", "/*?*/ uint64_t Box::get(Box* rdi) {"),
        ("_ZN3Box3addEl", "uint64_t Box::add(Box* rdi, long rsi) {"),
        // `return rsi;`: only the first location holds a result's address.
        (
            "_ZN3Box4fillEPc",
            "uint64_t Box::fill(Box* rdi, char* rsi) {",
        ),
    ] {
        let (header, signature) = declaration(&store, path, name);
        // Where the code leaves the return type open the header claims
        // none (`/*?*/`); the parameters are the same.
        assert_eq!(
            header.trim_start_matches("/*?*/ "),
            expected.trim_start_matches("/*?*/ ")
        );
        assert_eq!(
            signature["parameters"][0]["object_basis"], "scope_is_a_class_and_one_more_location",
            "{signature}"
        );
    }
}

/// A virtual call through `this` of a method whose class only the vtables
/// holding it give (no class in the image overrides the slot) is a call of
/// the static type's slot: the default text keeps the indirect call and
/// names the slot function in a comment; `--readable` prints the name as a
/// guess.
#[test]
fn a_virtual_call_of_a_static_type_stays_indirect() {
    let scratch = fixtures::Scratch::new("classes-virtual-static");
    let store = scratch.0.join("store");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/virtual_static");
    // On PE nothing gives the extent of the (Itanium) table, so `this` is
    // not proven and the call reads through the untyped parameter.
    for (file, entry, site, count, table, guesses) in [
        (
            "virt-tables.so",
            "0x16f0",
            "0x16fb",
            "rsi",
            "this->vftable",
            "1 marked /*~*/ (virtual call target 1)",
        ),
        (
            "virt.dll",
            "0x180001120",
            "0x180001130",
            "rdx",
            "*rcx",
            "2 marked /*~*/ (virtual call target 1, inferred this class 1)",
        ),
    ] {
        let path = dir.join(file);
        let path = path.to_str().unwrap();
        let answer = zword(&store, &["decompile", path, entry]);
        let calls = answer["classes"]["virtual_calls"].as_array().unwrap();
        assert_eq!(calls.len(), 1, "{file}: {answer}");
        assert_eq!(calls[0]["site"], site, "{file}: {answer}");
        assert_eq!(calls[0]["basis"], "this_of_method", "{file}: {answer}");
        assert_eq!(calls[0]["dynamic"], false, "{file}: {answer}");
        let text = answer["pseudocode"].as_str().unwrap();
        let line = text.lines().find(|line| line.contains(" * ")).unwrap();
        assert!(
            line.contains(&format!("(**(uint64_t*)({table} + 0x10))("))
                && line.ends_with(&format!("* {count} + 1;  // virtual: Crate::slot_2")),
            "{file}: {text}"
        );
        let readable = zword(&store, &["decompile", path, entry, "--readable"]);
        let text = readable["pseudocode"].as_str().unwrap();
        assert!(text.contains("Crate::slot_2/*~*/("), "{file}: {text}");
        assert!(
            text.contains(&format!("// guesses: {guesses}")),
            "{file}: {text}"
        );
    }
}

/// The pseudocode of the function at `address` in the `this_proofs`
/// fixture, in the default or the readable view.
fn proof_text(store: &Path, file: &str, address: &str, readable: bool) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/this_proofs")
        .join(file);
    let path = path.to_str().unwrap();
    let mut args = vec!["decompile", path, address];
    if readable {
        args.push("--readable");
    }
    let answer = zword(store, &args);
    answer["pseudocode"].as_str().unwrap().to_string()
}

#[test]
fn this_is_proven_only_for_functions_vtables_alone_enter() {
    let scratch = fixtures::Scratch::new("classes-this-proofs");
    let store = scratch.0.join("store");
    let proven = [
        (
            "proofs-tables.so",
            "0xb10",
            "struct Class_Shape *this /* this: Shape (proven: only vtables of Shape and of classes derived from it hold the function, and no other code, data or symbol refers to it) */",
        ),
        (
            "proofs-tables.so",
            "0xb20",
            "struct Class_Box *this /* this: Box (proven",
        ),
        (
            "proofs-tables.so",
            "0xb30",
            "struct Class_Named *this /* this: Named (proven",
        ),
        (
            "proofs-tables.so",
            "0xb50",
            "struct Class_Square *this /* this: Square (proven",
        ),
        (
            "proofs-tables.so",
            "0xb80",
            "/* this: Box + 0x10 (proven: only vtables of Box and of classes derived from it hold the function for the subobject at 0x10",
        ),
        // The first slot of a vftable is one; Shape::sides is the second.
        (
            "proofs.dll",
            "0x180001040",
            "struct Class_Square *this /* this: Square (proven",
        ),
        ("proofs.dll", "0x180001060", "/* this: Box + 0x10 (proven"),
    ];
    for (file, address, expected) in proven {
        let text = proof_text(&store, file, address, false);
        assert!(text.contains(expected), "{file} {address}: {text}");
        assert!(!text.contains("// this: "), "{file} {address}: {text}");
    }
    // Entered by a direct call, or folded with a function code calls or
    // data holds (on PE, the exported `peekers` right after Box's table
    // for Named, which ends there): the class is evidence only, and
    // `this` stays untyped.
    // Nothing gives the extent of a stripped ELF image's tables or of a
    // vftable past its first slot: what follows may be other data, so every
    // function there is evidence only too, and the line says which.
    let referred = "; other code, data or a symbol refers to it too)";
    let unknown = "; a word holding it lies past what is known of its table's extent and may be \
                   other data)";
    let entered = [
        ("proofs-tables.so", "0xb40", "Shape", referred),
        ("proofs-tables.so", "0xb60", "Shape", referred),
        ("proofs-tables.so", "0xb70", "Shape", referred),
        ("proofs.dll", "0x180001000", "Shape", referred),
        ("proofs.dll", "0x180001020", "Shape", referred),
        ("proofs.dll", "0x180001030", "Shape", referred),
        ("proofs.so", "0xb10", "Shape", unknown),
        ("proofs.so", "0xb20", "Box", unknown),
        ("proofs.so", "0xb50", "Square", unknown),
        ("proofs.dll", "0x180001010", "Shape", unknown),
    ];
    for (file, address, class, why) in entered {
        let text = proof_text(&store, file, address, false);
        assert!(
            text.contains(&format!("// this: Class_{class} inferred ({class}: ")),
            "{file} {address}: {text}"
        );
        assert!(text.contains(why), "{file} {address}: {text}");
        assert!(!text.contains("(proven"), "{file} {address}: {text}");
        assert!(
            !text.contains(&format!("Class_{class} *this")),
            "{file} {address}: {text}"
        );
        let readable = proof_text(&store, file, address, true);
        assert!(
            readable.contains(&format!("struct Class_{class} *this /*~*/")),
            "{file} {address}: {readable}"
        );
    }
}

/// A vtable ends at the end of its section and before data a symbol or
/// export names: the slots read past it (the loader's `.fini_array` and
/// `.init_array` entries on ELF, the exported `peekers` on PE) are no
/// slots, and their functions get no `Class::slot_N` name.
#[test]
fn a_vtable_ends_before_other_data() {
    let scratch = fixtures::Scratch::new("classes-table-ends");
    let store = scratch.0.join("store");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/this_proofs");
    for (file, class, offset, slots) in [("proofs.so", "Shape", 0, 4), ("proofs.dll", "Box", 16, 1)]
    {
        let path = dir.join(file);
        let answer = zword(
            &store,
            &["classes", path.to_str().unwrap(), "--detail", "full"],
        );
        let tables = answer["classes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == class)
            .unwrap_or_else(|| panic!("{file}: no {class}: {answer}"))["vtable_list"]
            .clone();
        let table = tables
            .as_array()
            .unwrap()
            .iter()
            .find(|table| table["offset"] == offset)
            .unwrap_or_else(|| panic!("{file}: {tables}"));
        assert_eq!(table["slots"], slots, "{file}: {tables}");
    }
    // The loader's routines after Shape's table keep the decompiler's
    // names.
    let path = dir.join("proofs.so");
    for (address, name) in [("0xac0", "sub_ac0("), ("0xb00", "sub_b00(")] {
        let answer = zword(&store, &["decompile", path.to_str().unwrap(), address]);
        let text = answer["pseudocode"].as_str().unwrap();
        assert!(text.contains(name), "{address}: {text}");
        assert!(!text.contains("::slot_"), "{address}: {text}");
    }
}

/// A linker that folds identical functions gives one body every name:
/// `Shape::width() const` and `Counter::get() const` share one in
/// `proofs-symbols.so`. Their classes differ, so neither symbol types the
/// declaration; a function with one name is typed from it. (The full
/// answer: a brief one does not say which table named the function.)
#[test]
fn folded_names_that_disagree_type_no_parameter() {
    let scratch = fixtures::Scratch::new("classes-folded-names");
    let store = scratch.0.join("store");
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/this_proofs/proofs-symbols.so");
    let path = path.to_str().unwrap();
    let folded = zword(&store, &["decompile", path, "0xb60", "--detail", "full"]);
    let text = folded["pseudocode"].as_str().unwrap();
    assert!(text.contains("(uint64_t rdi)"), "{text}");
    assert!(!text.contains("Shape const*"), "{text}");
    assert!(!text.contains("Counter const*"), "{text}");
    let single = zword(&store, &["decompile", path, "0xb10", "--detail", "full"]);
    let text = single["pseudocode"].as_str().unwrap();
    // The structure of the members it reads, and the symbol's type.
    assert!(
        text.contains("Shape::sides(struct Class_Shape *this /* Shape const* */"),
        "{text}"
    );
    // The complete and base object constructors share one body and agree.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/symbol_void/box.so");
    let store = scratch.0.join("store-box");
    let shared = zword(
        &store,
        &[
            "decompile",
            path.to_str().unwrap(),
            "0x1640",
            "--detail",
            "full",
        ],
    );
    let text = shared["pseudocode"].as_str().unwrap();
    assert!(
        text.contains("Box::Box(struct s_1640_1 *rdi /* Box* */, long rsi)"),
        "{text}"
    );
}

/// The linker folds `U::u` with `uw`, whose address `utable` holds, and
/// puts `utable` right after U's vtable: exported (`table_after`; the
/// export ends the table, in a DLL and in an executable without
/// relocations), or static and entered only through a pointer to its
/// second word (`table_mid`; nothing marks where the table ends). Either
/// way the word may be other data: `this` is not proven.
#[test]
fn an_exported_table_after_a_vtable_is_no_slot() {
    let scratch = fixtures::Scratch::new("classes-table-after");
    let store = scratch.0.join("store");
    for (file, address, why) in [
        (
            "table_after.dll",
            "0x180001000",
            "other code, data or a symbol refers to it too",
        ),
        (
            "table_after.exe",
            "0x140001000",
            "other code, data or a symbol refers to it too",
        ),
        (
            "table_mid.so",
            "0x7b0",
            "a word holding it lies past what is known of its table's extent and may be other data",
        ),
        (
            "table_mid.dll",
            "0x180001000",
            "a word holding it lies past what is known of its table's extent and may be other data",
        ),
    ] {
        let text = proof_text(&store, file, address, false);
        assert!(
            text.contains(&format!(
                "// this: Class_U inferred (U: U's vtable holds the function; {why})\n"
            )),
            "{file}: {text}"
        );
        assert!(!text.contains("(proven"), "{file}: {text}");
    }
}

/// `tests/fixtures/vtable_groups` (see its README): words that run into a
/// further table header of the same class's vtable group may still be
/// other data (data shaped like such a header can follow any table, and
/// what makes a base look dynamic can be ordinary data too), so nothing in
/// a stripped image gives a table's extent: every function the tables
/// hold is evidence only, wherever its table sits in the group.
#[test]
fn table_headers_after_a_table_prove_nothing() {
    let scratch = fixtures::Scratch::new("classes-vtable-groups");
    let store = scratch.0.join("store");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vtable_groups");
    for (file, address, class) in [
        ("groups.so", "0xc00", "M"),
        ("groups.so", "0xc10", "M"),
        ("groups.so", "0xc60", "M"),
        ("groups.so", "0xb80", "N"),
        ("groups.so", "0xbc0", "N"),
        ("shaped.so", "0x9f0", "X"),
        ("shaped.so", "0xa10", "X"),
        ("fakehdr.so", "0x1100", "X"),
        ("fakehdr.so", "0x1120", "X"),
        ("fakehdr.so", "0x1130", "X"),
        ("fakehdr-icf.so", "0x790", "X"),
        ("fakehdr-icf.so", "0x7b0", "X"),
        ("lasthdr.so", "0x960", "M"),
        ("lasthdr.so", "0x970", "M"),
        ("lasthdr.so", "0x990", "M"),
        ("lasthdr.so", "0x9a0", "M"),
        ("podbase.so", "0xc40", "Q"),
        ("podbase.so", "0xc50", "Q"),
        ("podbase.so", "0xc90", "T"),
        ("podbase.so", "0xd10", "T"),
        ("podbase.so", "0xce0", "R"),
        ("podbase.so", "0xd00", "R"),
        ("fakebase.so", "0x1120", "R"),
        ("fakebase.so", "0x1140", "R"),
        ("fakebase-chain.so", "0x1120", "R"),
        ("fakebase-chain.so", "0x1140", "R"),
        ("fakebase-tilist.so", "0x1120", "R"),
        ("fakebase-tilist.so", "0x1140", "R"),
        ("fakebase-fold.so", "0x900", "R"),
    ] {
        let path = dir.join(file);
        let answer = zword(&store, &["decompile", path.to_str().unwrap(), address]);
        let shown = answer["pseudocode"].as_str().unwrap();
        assert!(
            shown.contains(&format!("// this: Class_{class} inferred ({class}")),
            "{file} {address}: {shown}"
        );
        assert!(!shown.contains("(proven"), "{file} {address}: {shown}");
    }
}

/// Imported `_ZTV` sizes (`proofs-vtables.nm`, `nm -S` of the same build
/// with symbols) give the stripped `proofs.so` its tables' extent: a
/// function only vtables enter is typed, but the claim says it rests on
/// the annotation, and an answer without annotations drops it. Slots the
/// sizes do not cover stay unproven.
#[test]
fn annotated_vtable_sizes_prove_given_the_annotation() {
    let scratch = fixtures::Scratch::new("classes-annotated-sizes");
    let store = scratch.0.join("store");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/this_proofs");
    let path = dir.join("proofs.so");
    let path = path.to_str().unwrap();
    let text = |extra: &[&str]| {
        let mut args = vec!["decompile", path, "0xb10"];
        args.extend_from_slice(extra);
        zword(&store, &args)["pseudocode"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let before = text(&[]);
    assert!(before.contains("// this: Class_Shape inferred"), "{before}");
    let list = dir.join("proofs-vtables.nm");
    let imported = zword(
        &store,
        &[
            "interop-import",
            path,
            list.to_str().unwrap(),
            "--format",
            "nm",
        ],
    );
    assert_eq!(imported["status"], "applied", "{imported}");
    let shown = text(&[]);
    assert!(
        shown.contains(
            "struct Class_Shape *this /* this: Shape (proven given annotation import:symbols:"
        ),
        "{shown}"
    );
    assert!(!shown.contains("(proven:"), "{shown}");
    let bare = text(&["--no-annotations"]);
    assert!(bare.contains("// this: Class_Shape inferred"), "{bare}");
    assert!(!bare.contains("(proven"), "{bare}");
    let square = |store: &Path| {
        zword(store, &["decompile", path, "0xb50"])["pseudocode"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let shown = square(&store);
    assert!(
        shown.contains("/* this: Square (proven given annotation import:symbols:"),
        "{shown}"
    );
    // A size that ends at Square's table header covers none of its slots:
    // Square::area (its first slot) is no longer proven.
    let edit = serde_json::json!({"kind": "vtable_size", "address": "0x2c78",
                      "value": {"name": "_ZTV6Square", "size": 16}});
    let applied = zword(&store, &["annotate", path, "--edits", &edit.to_string()]);
    assert_eq!(applied["status"], "applied", "{applied}");
    let shown = square(&store);
    assert!(!shown.contains("(proven"), "{shown}");
}

/// `symbol_units`: the header states the type the mangled name gives a
/// parameter, so the body counts in that type's unit, or says by a cast in
/// which other one.
#[test]
fn the_type_of_a_symbol_fixes_the_unit_of_the_body() {
    let scratch = fixtures::Scratch::new("classes-units");
    let store = scratch.0.join("store");
    let image = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/symbol_units/units.so");
    let image = image.to_str().unwrap();
    for (symbol, header, holds) in [
        (
            "_Z6def_ofPK4Item",
            "(Item const* rdi)",
            "*(uint16_t*)((uint64_t)rdi + 0x30)",
        ),
        (
            "_Z7kind_ofPK4Item",
            "(Item const* rdi)",
            "*(uint8_t*)((uint64_t)rdi + 0x34)",
        ),
        ("_Z5tableP3Reg", "*rdi /* Reg* */)", "rdi->field_18"),
        (
            "_Z6shortsPK5Smalli",
            "(Small const* rdi, int rsi)",
            "*(uint16_t*)((uint64_t)rdi + 6)",
        ),
        ("_Z5givenPK4Item", "(Item const* rdi)", "size_of(*rdi, 3)"),
        ("_Z6handedR4Item", "(Item& rdi)", "size_of(rdi, 4)"),
        ("_Z4stepRli", "(long& rdi, int rsi)", "(&rdi)[3]"),
        ("_Z4wordPKc", "(char const* rdi)", "*(uint32_t*)(rdi + 8)"),
        ("_Z6letterPKc", "(char const* rdi)", "*(uint8_t*)(rdi + 3)"),
        (
            "_Z4widePKj",
            "(unsigned int const* rdi)",
            "*(uint64_t*)((uint64_t)rdi + 8)",
        ),
    ] {
        let answer = zword(&store, &["decompile", image, symbol]);
        let text = answer["pseudocode"].as_str().unwrap();
        assert!(text.contains(header), "{symbol}: no `{header}` in\n{text}");
        assert!(text.contains(holds), "{symbol}: no `{holds}` in\n{text}");
    }
    // The structure the body reads is the parameter's declared type.
    let answer = zword(&store, &["decompile", image, "_Z4bothPK4Item"]);
    let text = answer["pseudocode"].as_str().unwrap();
    assert!(
        text.contains(" *rdi") && text.contains("rdi->field_30"),
        "{text}"
    );
    assert!(!text.contains("Item const* rdi"), "{text}");
}

/// The named virtual calls of a function, as class and slot, and how many
/// calls through a virtual table it leaves unnamed.
fn named_calls(store: &Path, image: &str, function: &str) -> (Vec<(String, u64)>, usize) {
    let answer = zword(store, &["decompile", image, function]);
    let classes = &answer["classes"];
    let mut named: Vec<_> = classes["virtual_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|call| {
            let class = call["class"].as_str().unwrap_or("?").to_owned();
            (class, call["slot"].as_u64().unwrap())
        })
        .collect();
    named.sort();
    let unnamed = classes["unresolved"].as_array();
    (named, unnamed.map_or(0, Vec::len))
}

/// Whether each virtual call `function` makes has a class that holds only
/// unless the object was built again, the same in the rows and in the text.
fn marks(store: &Path, image: &str, function: &str) -> Vec<bool> {
    let answer = zword(store, &["decompile", image, function]);
    let rows: Vec<bool> = answer["classes"]["virtual_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|call| {
            let marked = call["unless_rebuilt"] == true;
            assert!(!marked || call["dynamic"] == false, "{call}");
            marked
        })
        .collect();
    let text = answer["pseudocode"].as_str().unwrap();
    let shown = text
        .lines()
        .filter(|line| line.contains("// virtual: ") && line.contains("::slot_1 (unless rebuilt)"))
        .count();
    let marked = rows.iter().filter(|&&marked| marked).count();
    assert_eq!(shown, marked, "{image} {function}: {text}");
    rows
}

/// `built_objects`: a function that writes the address of a virtual table
/// builds its first argument only where it writes it there. One with an
/// object in its own frame says nothing of the class of what it is passed.
#[test]
fn a_function_with_an_object_of_its_own_builds_no_argument() {
    let scratch = fixtures::Scratch::new("classes-built-objects");
    let store = scratch.0.join("store");
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/built_objects");
    for (file, optimised) in [
        ("gcc-O0.so", false),
        ("gcc-O2.so", true),
        ("msvc-Od.dll", false),
        ("msvc-O2.dll", true),
    ] {
        let image = folder.join(file);
        let image = image.to_str().unwrap();
        for function in [
            "after_scan",
            "after_probe",
            "after_own",
            "after_second",
            "after_fill",
            "after_adopt",
            "after_refit",
        ] {
            let (named, unnamed) = named_calls(&store, image, function);
            assert_eq!(named, [], "{file} {function}");
            assert!(unnamed > 0, "{file} {function}");
        }
        // The object the function itself or its callee has built. Without
        // optimisation each `put_` calls a constructor that returns its
        // argument; with it the call of `on_own` is a direct one.
        let built: &[(&str, &str, u64)] = if optimised {
            &[
                ("on_finder", "Finder", 2),
                ("on_finder_later", "Finder", 3),
                ("on_board", "Board", 2),
                ("on_either", "Board", 2),
                ("on_member", "Finder", 2),
            ]
        } else {
            &[("on_own", "Finder", 2)]
        };
        for &(function, class, slot) in built {
            let (named, unnamed) = named_calls(&store, image, function);
            assert_eq!(named, [(class.to_owned(), slot)], "{file} {function}");
            assert_eq!(unnamed, 0, "{file} {function}");
        }
    }
}

/// `built_objects`: the class a symbol gives a parameter belongs to the
/// register that parameter arrives in, after the address of a result
/// returned in memory and not counting floating-point ones; and a class
/// without the slot is not named for it.
#[test]
fn a_declared_class_goes_with_the_register_of_its_parameter() {
    let scratch = fixtures::Scratch::new("classes-typed-parameters");
    let store = scratch.0.join("store");
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/built_objects");
    for file in ["typed-O0.so", "typed-O2.so"] {
        let image = folder.join(file);
        let image = image.to_str().unwrap();
        for (function, named, unnamed) in [
            ("_ZNK5Owner3askEP4ToolP5Shape", &[][..], 1),
            ("_ZNK5Owner7measureEP5Shape", &[("Shape", 1)], 0),
            ("_ZNK5Owner5countEP5Shape", &[("Shape", 1)], 0),
            ("_Z6scaledfP5ShapeP4Tool", &[("Shape", 1), ("Tool", 1)], 0),
            ("_Z6hollowP5Shape", &[], 1),
            // A member of a class without a virtual function, and a function
            // that never returns the result it may have in memory.
            ("_ZN3Kit4bothEP5ShapeP4Tool", &[], 2),
            ("_Z7endlessP4ToolP5Shape", &[], 1),
        ] {
            let named: Vec<_> = named.iter().map(|&(c, s)| (c.to_owned(), s)).collect();
            assert_eq!(
                named_calls(&store, image, function),
                (named, unnamed),
                "{file} {function}"
            );
        }
    }
}

/// `built_objects`: a second object is built in the room of a first one, by
/// a pointer read from memory, handed back by a call, kept in a global,
/// chosen on two paths or in a loop. The class of the first one is not that
/// of the call; what the code does not show stays unnamed.
#[test]
fn an_object_built_over_another_is_not_named_after_it() {
    let scratch = fixtures::Scratch::new("classes-rebuilt-objects");
    let store = scratch.0.join("store");
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/built_objects");
    // The functions no table exports, by address: `rebuilds`, `passes_on`,
    // `use` and `poke`. GCC -O2 leaves no virtual call in `passes_on`.
    for (file, inner) in [
        (
            "rebuilt-gcc-O1.so",
            ["0x1685", "0x16a7", "0x17fb", "0x180f"],
        ),
        ("rebuilt-gcc-O2.so", ["0x19e0", "", "0x1b90", "0x1bb0"]),
        (
            "rebuilt-msvc-O1.dll",
            ["0x1800012c0", "0x180001270", "0x1800013f8", "0x180001280"],
        ),
        (
            "rebuilt-msvc-O2.dll",
            ["0x1800013a0", "0x180001330", "0x180001510", "0x180001340"],
        ),
    ] {
        let [rebuilds, passes_on, uses, poke] = inner;
        let image = folder.join(file);
        let image = image.to_str().unwrap();
        // What the callers pass is known only after every function was read.
        let output = scratch.0.join(format!("{file}.tsv"));
        let output = output.to_str().unwrap();
        zword(&store, &["sweep-export", image, "--output", output]);
        let mut wrong = Vec::new();
        for (function, class) in [
            ("box_held", "Box"),
            ("box_restart", "Box"),
            ("box_handed_back", "Box"),
            ("box_global", "Box"),
            ("box_from_global", "Box"),
            ("box_struct", "Box"),
            ("box_one_of", "Box"),
            ("box_every", "Box"),
            ("box_along", "Box"),
            ("box_last_of", "Box"),
            ("box_some_path", "Box"),
            ("box_second", "Box"),
            ("box_wrapped", "Box"),
            ("box_asked", "Box"),
            ("round_touched", "Round"),
            (rebuilds, "Box"),
            (passes_on, "Box"),
            (uses, "Saw"),
            (poke, "Paint"),
        ] {
            if function.is_empty() {
                continue;
            }
            let (named, unnamed) = named_calls(&store, image, function);
            let direct = function == "round_touched" && file.ends_with(".dll");
            assert!(
                !named.is_empty() || unnamed > 0 || direct,
                "{file} {function}"
            );
            if named.iter().any(|(name, _)| name != class) {
                wrong.push((function, named.clone()));
            }
            // Here every step is in code that is read. MSVC calls the
            // function of `round_touched` directly.
            if !direct
                && ["box_second", "box_wrapped", "round_touched", rebuilds].contains(&function)
            {
                assert!(!named.is_empty(), "{file} {function}");
            }
        }
        assert_eq!(wrong, [], "{file}");
    }
}

/// `built_objects/based.cpp`: the object is built again by a function that
/// gets a pointer to its second base, or to a member with a virtual function.
/// The first class is not that of the call. A base that a function leaves
/// alone does not end the proof. A member without a table that goes to a
/// function not known to leave it alone keeps the name, marked.
#[test]
fn an_object_rebuilt_from_its_second_base_is_not_named_after_the_first() {
    let scratch = fixtures::Scratch::new("classes-based-objects");
    let store = scratch.0.join("store");
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/built_objects");
    for file in [
        "based-gcc-O1.so",
        "based-gcc-O2.so",
        "based-msvc-O1.dll",
        "based-msvc-O2.dll",
    ] {
        let image = folder.join(file);
        let image = image.to_str().unwrap();
        // What the callers pass is known only after every function was read.
        let output = scratch.0.join(format!("{file}.tsv"));
        let output = output.to_str().unwrap();
        zword(&store, &["sweep-export", image, "--output", output]);
        let mut wrong = Vec::new();
        for (function, class) in [
            ("busy_base", "Busy"),
            ("busy_later", "Busy"),
            ("busy_last", "Busy"),
            ("busy_kept", "Busy"),
            ("busy_held", "Busy"),
            ("busy_pool", "Busy"),
            ("busy_parameter", "Busy"),
            ("other_owner", "Other"),
            ("idle_member", "Idle"),
            ("idle_members", "Idle"),
            ("idle_base", "Idle"),
        ] {
            let (named, unnamed) = named_calls(&store, image, function);
            // MSVC calls the function of `idle_base` directly.
            let direct = function == "idle_base" && file.ends_with(".dll");
            assert!(
                !named.is_empty() || unnamed > 0 || direct,
                "{file} {function}"
            );
            if named.iter().any(|(name, _)| name != class) {
                wrong.push((function, named.clone()));
            }
            if class == "Idle" && !direct {
                assert!(!named.is_empty(), "{file} {function}");
                let marked = function != "idle_base";
                assert_eq!(
                    marks(&store, image, function),
                    [marked],
                    "{file} {function}"
                );
            }
        }
        assert_eq!(wrong, [], "{file}");
    }
}

/// `built_objects/behind.cpp`: a function not known to leave the object alone
/// is given an address in it, or at its end, at which no table is stored, or
/// one that is given none may have the object's address. Some build another
/// object there and some do not, which the code of the caller does not tell:
/// the first object's class is never printed as a fact.
#[test]
fn a_class_that_rests_on_what_a_call_did_is_marked() {
    let scratch = fixtures::Scratch::new("classes-behind-objects");
    let store = scratch.0.join("store");
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/built_objects");
    for file in [
        "behind-gcc-O1.so",
        "behind-gcc-O2.so",
        "behind-msvc-O1.dll",
        "behind-msvc-O2.dll",
    ] {
        let image = folder.join(file);
        let image = image.to_str().unwrap();
        let output = scratch.0.join(format!("{file}.tsv"));
        let output = output.to_str().unwrap();
        zword(&store, &["sweep-export", image, "--output", output]);
        // The class of the object the call runs on, and the one built first.
        for (function, class, first) in [
            ("tri_filled", "Tri", "Round"),
            ("tri_filled_one", "Tri", "Round"),
            ("done_expired", "Done", "Wait"),
            ("tri_swapped", "Tri", "Round"),
            ("round_counted", "Round", "Round"),
            ("reel_built", "Reel", "Reel"),
        ] {
            let (named, unnamed) = named_calls(&store, image, function);
            // g++ calls the function of `reel_built` directly at -O2.
            if named.is_empty() && function == "reel_built" && file == "behind-gcc-O2.so" {
                assert_eq!(unnamed, 0, "{file}");
                continue;
            }
            // g++ builds the `Done` in the caller at -O2: it is proven.
            if named == [(class.to_owned(), 1)] && class != first {
                continue;
            }
            assert_eq!(named, [(first.to_owned(), 1)], "{file} {function}");
            assert_eq!(marks(&store, image, function), [true], "{file} {function}");
        }
        // Proven: the function writes only the member, or no call follows
        // the one that keeps the address.
        for function in ["round_raised", "round_noted"] {
            let (named, _) = named_calls(&store, image, function);
            assert_eq!(named, [("Round".to_owned(), 1)], "{file} {function}");
            assert_eq!(marks(&store, image, function), [false], "{file} {function}");
        }
        // The callee of `passes_tri` is passed what was a `Round`.
        let answer = zword(&store, &["decompile", image, "passes_tri"]);
        let text = answer["pseudocode"].as_str().unwrap();
        let (_, callee) = text.rsplit_once("sub_").unwrap();
        let callee = format!("0x{}", callee.split('(').next().unwrap());
        assert_eq!(marks(&store, image, &callee), [true], "{file}");
        let answer = zword(&store, &["decompile", image, &callee]);
        let parameter = &answer["classes"]["parameters"][0];
        assert_eq!(parameter["class"], "Round", "{file}: {answer}");
        assert_eq!(parameter["unless_rebuilt"], true, "{file}: {answer}");
        let text = answer["pseudocode"].as_str().unwrap();
        assert!(
            text.contains("/* points to Round (unless rebuilt) (inferred: "),
            "{file}: {text}"
        );
    }
}

/// `class_own/own.cpp`: the functions that set a `Meter` up are in no table,
/// so the class layout has none of their members. The members they store are
/// fields all the same, with the offsets and widths of the source, and each
/// says that it comes from the function itself.
#[test]
fn members_only_the_shown_function_accesses_are_fields() {
    let scratch = fixtures::Scratch::new("classes-own-fields");
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_own");
    for file in ["own.so", "own.dll"] {
        let store = scratch.0.join(file);
        let image = folder.join(file);
        for function in ["set_up", "set_up_twice"] {
            let answer = zword(
                &store,
                &["decompile", image.to_str().unwrap(), function, "--readable"],
            );
            let text = format!(
                "{}\n{}",
                answer["class_layout"],
                answer["pseudocode"].as_str().unwrap()
            );
            for (offset, bits) in [("8", 32), ("c", 32), ("10", 64), ("18", 16), ("20", 64)] {
                assert!(
                    text.contains(&format!("this->field_{offset} = ")),
                    "{file} {function} {offset}:\n{text}"
                );
                assert!(
                    text.contains(&format!(
                        "uint{bits}_t field_{offset};  // from this function's own accesses"
                    )),
                    "{file} {function} {offset}:\n{text}"
                );
            }
            assert!(
                !text.contains("(uint8_t *)this"),
                "{file} {function}:\n{text}"
            );
        }
    }
}

/// `tests/fixtures/this_classes/shapes.dll`: `poke` calls `sound` through
/// slot 2 of the object's table, at 0x10 of it, which `Dog` fills with the
/// function at 0x1800011e0. A name a user gives that function is shown for
/// the call, and only while annotations are.
#[test]
fn a_name_given_to_a_slot_function_names_the_virtual_call() {
    let scratch = fixtures::Scratch::new("classes-stated-slot");
    let store = scratch.0.join("store");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/this_classes/shapes.dll");
    let path = path.to_str().unwrap();
    zword(
        &store,
        &[
            "types-define",
            path,
            "--c",
            "struct Dog { void *vt; int legs; };",
        ],
    );
    let signature = "int poke(struct Dog *d, int n)";
    zword(
        &store,
        &[
            "types-apply",
            path,
            "--address",
            "0x180001090",
            "--signature",
            signature,
        ],
    );
    let line = |flags: &[&str]| {
        let mut arguments = vec!["decompile", path, "0x180001090"];
        arguments.extend(flags);
        let answer = zword(&store, &arguments);
        let text = answer["pseudocode"].as_str().unwrap().to_owned();
        text.lines()
            .find(|line| line.contains("v1 = "))
            .unwrap()
            .to_owned()
    };
    assert!(
        line(&[]).ends_with("  // virtual: Dog::slot_2"),
        "{}",
        line(&[])
    );
    zword(
        &store,
        &[
            "annotate",
            path,
            "--kind",
            "function_name",
            "--address",
            "0x1800011e0",
            "--value",
            "dog_sound",
        ],
    );
    // Still the indirect call the code makes: a Puppy's may be another.
    assert!(
        line(&[]).ends_with(
            "(**(uint64_t*)(d->vt + 0x10))(/*?*/ d, ?) /* arguments inferred */;  // virtual: dog_sound"
        ),
        "{}",
        line(&[])
    );
    assert!(line(&["--readable"]).contains("dog_sound/*~*/("));
    assert!(line(&["--no-annotations"]).ends_with("  // virtual: Dog::slot_2"));
    let callees = zword(&store, &["callees", path, "0x180001090"]);
    let calls = callees["virtual_callees"]["calls"].as_array().unwrap();
    assert_eq!(calls[0]["name"], "dog_sound", "{callees}");
    assert_eq!(calls[0]["name_source"], "annotation", "{callees}");
    assert_eq!(calls[1]["name"], "Dog::slot_3", "{callees}");
    assert!(calls[1].get("name_source").is_none(), "{callees}");
}

/// The slots of `Shape::area` and `Shape::rim` hold the routine a runtime
/// has for pure functions: no call through them is meant for it, once its
/// name says what it is. `Shape::rank` has a function of its own.
#[test]
fn the_routine_in_pure_slots_names_no_virtual_call() {
    for (file, drive, routine, rank, [area, rim]) in [
        (
            "calls.dll",
            "0x180001180",
            "0x180001160",
            "0x180001110",
            [0, 1],
        ),
        ("calls.so", "0x1100", "0x1060", "0x1050", [0, 1]),
    ] {
        let scratch = fixtures::Scratch::new(&format!("classes-pure-{file}"));
        let store = scratch.0.join("store");
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/stated_calls")
            .join(file);
        let path = path.to_str().unwrap();
        zword(
            &store,
            &[
                "types-define",
                path,
                "--c",
                "struct Shape { void *table; };",
            ],
        );
        zword(
            &store,
            &[
                "types-apply",
                path,
                "--address",
                drive,
                "--signature",
                "int drive(struct Shape *s, int n)",
            ],
        );
        let name = |address: &str, value: &str| {
            zword(
                &store,
                &[
                    "annotate",
                    path,
                    "--kind",
                    "function_name",
                    "--address",
                    address,
                    "--value",
                    value,
                ],
            )
        };
        name(rank, "shape_rank");
        for stub in ["_purecall"] {
            name(routine, stub);
            for flags in [&[][..], &["--readable"]] {
                let mut arguments = vec!["decompile", path, drive];
                arguments.extend(flags);
                let answer = zword(&store, &arguments);
                let text = answer["pseudocode"].as_str().unwrap();
                assert!(!text.contains(stub), "{file}: {text}");
                assert!(text.contains("shape_rank"), "{file}: {text}");
                for slot in [area, rim] {
                    let shown = format!("Shape::slot_{slot}");
                    assert!(text.contains(&shown), "{file}: {text}");
                }
            }
            let callees = zword(&store, &["callees", path, drive]);
            assert!(!callees["virtual_callees"].to_string().contains(stub));
        }
        // The listing of the table is of the functions in it.
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_zword"))
            .args(["vtables", path, "--query", "Shape", "--store"])
            .arg(&store)
            .output()
            .unwrap();
        let listing = String::from_utf8(output.stdout).unwrap();
        let rows: Vec<Vec<&str>> = listing
            .lines()
            .filter(|line| line.starts_with("Shape\t"))
            .map(|line| line.split('\t').collect())
            .collect();
        assert_eq!(rows.len(), 3, "{file}: {listing}");
        for (row, kind, name) in [
            (&rows[0], "pure", "_purecall"),
            (&rows[1], "pure", "_purecall"),
            (&rows[2], "code", "shape_rank"),
        ] {
            assert_eq!(row[5], kind, "{file}: {listing}");
            assert_eq!(row[7], name, "{file}: {listing}");
            assert_eq!(row[8], "annotation", "{file}: {listing}");
        }
    }
}

/// Whatever a user calls it, the routine of pure functions is known by its
/// code where the runtime of the compiler is linked into the image (`pure`),
/// and by its places where classes without a common base hold it (`names`).
/// Not by that it does not return: `Job::fatal` does not either, and its name
/// stands at the calls of it.
#[test]
fn a_function_that_does_not_return_keeps_the_name_a_user_gave_it() {
    let decompile = |file: &str, class: &str, caller: &str, routine: &str| {
        let scratch = fixtures::Scratch::new(&format!("classes-{class}-{file}"));
        let store = scratch.0.join("store");
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/stated_calls")
            .join(file);
        let path = path.to_str().unwrap();
        let define = format!("struct {class} {{ void *table; }};");
        zword(&store, &["types-define", path, "--c", &define]);
        let address = zword(&store, &["decompile", path, caller])["address"].clone();
        let address = address.as_str().unwrap();
        let signature = format!("int {caller}(struct {class} *object, int n)");
        zword(
            &store,
            &[
                "types-apply",
                path,
                "--address",
                address,
                "--signature",
                &signature,
            ],
        );
        zword(
            &store,
            &[
                "annotate",
                path,
                "--kind",
                "function_name",
                "--address",
                routine,
                "--value",
                "named_by_hand",
            ],
        );
        zword(&store, &["decompile", path, caller])["pseudocode"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    for (file, routine) in [("names.dll", "0x180001120"), ("names.so", "0x1030")] {
        let text = decompile(file, "Job", "fail", routine);
        assert!(text.contains("// virtual: named_by_hand"), "{file}: {text}");
    }
    for (file, class, caller, routine) in [
        ("names.dll", "Door", "enter", "0x1800011a0"),
        ("names.so", "Door", "enter", "0x1050"),
        ("pure.dll", "Shape", "drive", "0x1800010b0"),
        ("pure.so", "Shape", "drive", "0x1030"),
    ] {
        let text = decompile(file, class, caller, routine);
        let slot = format!("// virtual: {class}::slot_0");
        assert!(text.contains(&slot), "{file}: {text}");
        assert!(!text.contains("named_by_hand"), "{file}: {text}");
    }
}

/// `tests/fixtures/base_names/names.cpp`: GCC leaves out the vtables of
/// `Shape`, `Tool` and `Cheap`, whose constructors it inlines. What two classes
/// have from one of them is named after that base, not after the class whose
/// table lies first, and a line says what the name rests on.
#[test]
fn a_function_inherited_from_a_base_without_a_vtable_is_named_after_it() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/base_names/names.so");
    let scratch = fixtures::Scratch::new("classes-base-names");
    let root = scratch.0.join("store");
    for (address, class, holders) in [
        ("0x10b0", "Shape", "Square, Round"),
        ("0x1110", "Tool", "Saw, File"),
        ("0x1170", "Cheap", "Nail, Bolt"),
    ] {
        let answer = zword(&root, &["decompile", path.to_str().unwrap(), address]);
        let text = answer["pseudocode"].as_str().unwrap();
        assert!(text.contains(&format!(" {class}::slot_1(")), "{text}");
        assert!(
            text.contains(&format!(
                "// class: {class} inferred (the nearest base of the 2 classes whose vtables \
                 hold the function; the image has no vtable of its own), or the same code of \
                 {holders}\n"
            )),
            "{text}"
        );
    }
}

/// `tests/fixtures/base_names/calls.cpp`: `count` calls `Shape::sides`, whose
/// class has no vtable in the image, and `Pet::legs`, whose class has one that
/// holds it. The first name is a guess and marked so in both views; the text of
/// `Shape::sides` itself has the line that says why.
#[test]
fn a_call_marks_the_name_after_an_inferred_base() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/base_names/calls.so");
    let path = path.to_str().unwrap();
    let scratch = fixtures::Scratch::new("classes-base-calls");
    let root = scratch.0.join("store");
    for view in [&[][..], &["--readable"]] {
        let mut arguments = vec!["decompile", path, "0x10a0"];
        arguments.extend(view);
        let answer = zword(&root, &arguments);
        let text = answer["pseudocode"].as_str().unwrap();
        assert!(text.contains("Shape::slot_1/*~*/("), "{text}");
        assert!(text.contains("Pet::slot_1("), "{text}");
        assert_eq!(answer["classes"]["inherited_names"], 1, "{answer}");
        assert_eq!(
            text.contains("name after an inferred base or one of several classes 1"),
            !view.is_empty(),
            "{text}"
        );
        let mut arguments = vec!["decompile", path, "0x10d0"];
        arguments.extend(view);
        let answer = zword(&root, &arguments);
        let text = answer["pseudocode"].as_str().unwrap();
        assert!(text.contains(" Shape::slot_1("), "{text}");
        assert!(text.contains("or the same code of Square, Round"), "{text}");
    }
}

/// `tests/fixtures/base_names/apart.cpp`: gold folds `Lamp::light` and
/// `Pump::push`, whose classes have nothing in common. `use_push` calls the
/// second; the name after the first is a guess in both views.
#[test]
fn a_call_marks_the_name_after_the_first_of_unrelated_classes() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/base_names/apart.so");
    let path = path.to_str().unwrap();
    let scratch = fixtures::Scratch::new("classes-base-apart");
    let root = scratch.0.join("store");
    for view in [&[][..], &["--readable"]] {
        let shown = |address| {
            let mut arguments = vec!["decompile", path, address];
            arguments.extend(view);
            let answer = zword(&root, &arguments);
            answer["pseudocode"].as_str().unwrap().to_owned()
        };
        let text = shown("0x460");
        assert!(text.contains("::slot_0/*~*/("), "{text}");
        let text = shown("0x410");
        assert!(text.contains("// class: one of Lamp, Pump ("), "{text}");
        assert!(text.contains("::slot_0("), "{text}");
    }
}

/// `tests/fixtures/base_names/folded.cpp`, linked by MSVC and by gold: `area`
/// of `Square` and of `Round` is one function, and pure in `Shape`. `measure`
/// calls it by that function's name, which must not state `Shape` as a fact.
#[test]
fn a_call_of_a_folded_override_marks_the_name_of_the_base() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/base_names");
    let scratch = fixtures::Scratch::new("classes-base-folded");
    let root = scratch.0.join("store");
    for (file, measure) in [("folded.dll", "0x180001080"), ("folded.so", "0x530")] {
        let path = directory.join(file);
        for view in [&[][..], &["--readable"]] {
            let mut arguments = vec!["decompile", path.to_str().unwrap(), measure];
            arguments.extend(view);
            let answer = zword(&root, &arguments);
            let text = answer["pseudocode"].as_str().unwrap();
            assert!(!text.contains("Shape::slot_0("), "{text}");
            assert!(text.contains("Shape::slot_0/*~*/("), "{text}");
        }
    }
}

/// `tests/fixtures/base_names/pure.cpp`: the slot of `Shape::area` in the
/// tables of `Flat` and `Solid` holds the runtime's `_purecall`, which is a
/// function of no class. `Shape::sides` is still named after `Shape`.
#[test]
fn the_routine_of_pure_functions_is_named_after_no_class() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/base_names/pure.dll");
    let scratch = fixtures::Scratch::new("classes-base-pure");
    let root = scratch.0.join("store");
    let text = |address: &str| {
        let answer = zword(&root, &["decompile", path.to_str().unwrap(), address]);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    let routine = text("0x180001e70");
    assert!(!routine.contains("::slot_"), "{routine}");
    assert!(!routine.contains("// class:"), "{routine}");
    let sides = text("0x1800010c0");
    assert!(sides.contains(" Shape::slot_1("), "{sides}");
}
