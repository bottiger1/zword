//! What a call passes, and what a function takes, where the C++ symbols or
//! a variadic prologue say more than the code reads: on
//! `tests/fixtures/declared_arguments`, built by g++ and MSVC, the source
//! beside it. The expected lists are the source's calls, and what
//! `objdump -d` shows in the registers before each.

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
                .join("tests/fixtures/declared_arguments")
                .join(file),
            // The store refuses redirected roots.
            store: std::env::temp_dir().canonicalize().unwrap().join(format!(
                "zword-declared-arguments-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )),
        }
    }

    fn text(&self, function: &str) -> String {
        self.shown(function, &[])
    }

    fn shown(&self, function: &str, flags: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .arg("decompile")
            .arg(&self.image)
            .args([function, "--text", "--no-pdb", "--store"])
            .arg(&self.store)
            .args(flags)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{function}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// The registers the definition of `function` declares.
    fn parameters(text: &str) -> Vec<&str> {
        let header = text
            .lines()
            .find(|line| line.ends_with(") {") && !line.starts_with([' ', '/', '}']))
            .unwrap_or_else(|| panic!("{text}"));
        let list = header.split_once('(').unwrap().1;
        list.trim_end_matches(") {")
            .split(", ")
            .map(|parameter| parameter.rsplit([' ', '*']).next().unwrap())
            .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store);
    }
}

/// `record(lines, "line %", amount)`: `amount` is still in the register the
/// caller got it in and no instruction writes it before the call, but the
/// callee's prologue saves that register for `va_arg`. The caller's symbol
/// says where its own parameters end: `note(int, int)` returns 1, so no
/// hidden result pointer makes it one more.
#[test]
fn a_variable_argument_the_caller_only_hands_on_is_shown() {
    let gcc = Fixture::of("declared_gcc.so");
    let text = gcc.text("_ZN3Log4noteEii");
    assert!(text.contains(r#""line %""#), "{text}");
    assert!(text.contains(", /*?*/ rdx)"), "{text}");
    assert_eq!(Fixture::parameters(&text), ["rdi", "rsi", "rdx"], "{text}");
    // Both variable arguments moved for the call; RDX, R8 and R9 hold no
    // parameter of `both(int, int) const`.
    let text = gcc.text("_ZNK3Log4bothEii");
    assert!(!text.contains("/*?*/"), "{text}");
    assert!(text.contains(", (uint32_t)rdx)"), "{text}");
    assert_eq!(Fixture::parameters(&text), ["rdi", "rsi", "rdx"], "{text}");
    // MSVC: `amount` stays in R8, and the callee homes R8 and R9.
    let msvc = Fixture::of("declared.dll");
    let text = msvc.text("?note@Log@@QEAAHHH@Z");
    assert!(text.contains(" /* r8, r9? */)"), "{text}");
}

/// Nothing says how many parameters a C function has: every register it
/// received that the variadic callee saves may be an argument, but that is
/// no evidence of a parameter.
#[test]
fn a_c_function_hands_on_registers_that_are_no_parameters_of_its_own() {
    let gcc = Fixture::of("declared_gcc.so");
    for (function, list, parameters) in [
        ("noted", ", rsi /* rcx, r8, r9? */)", &["rdi", "rsi"][..]),
        // Another library's function: nothing of its code is known, its
        // symbol ends in `...`.
        ("asks_distant", ", rdi /* rcx, r8, r9? */)", &["rdi"]),
    ] {
        let text = gcc.text(function);
        assert!(text.contains(list), "{text}");
        assert_eq!(Fixture::parameters(&text), parameters, "{text}");
    }
    // One with a C name may be anything: the clause every such call has.
    let text = gcc.text("asks_another");
    assert!(text.contains(", rdi)"), "{text}");
    assert!(
        text.contains("no known prototype may also take arguments this function received"),
        "{text}"
    );
}

/// `spare(int, int, const char *)` reads its first parameter only.
#[test]
fn a_function_declares_the_parameters_its_symbol_says_it_takes() {
    let gcc = Fixture::of("declared_gcc.so");
    let text = gcc.text("_Z5spareiiPKc");
    assert_eq!(Fixture::parameters(&text), ["rdi", "rsi", "rdx"], "{text}");
}

/// The seventh argument is pushed for the call and its slot popped into
/// RDX after it, which only gives the stack back.
#[test]
fn a_stack_argument_whose_slot_is_popped_later_is_shown() {
    let gcc = Fixture::of("declared_gcc.so");
    for (function, list) in [
        ("_Z10gives_backii", ", 3, 4, 5, 6, 0)"),
        ("_Z23gives_back_to_a_pointerPFiiEi", ", 2, 3, 4, 5, 6, 9)"),
    ] {
        let text = gcc.text(function);
        assert!(text.contains(list), "{text}");
        assert!(!text.contains("// partial"), "{text}");
    }
}

/// The arguments of the call of `callee` in `text`; none of them holds a
/// comma of its own here.
fn passed<'a>(text: &'a str, callee: &str) -> Vec<&'a str> {
    let call = text
        .lines()
        .skip_while(|line| !line.ends_with(") {"))
        .skip(1)
        .find_map(|line| line.split_once(callee))
        .unwrap_or_else(|| panic!("{callee}: {text}"))
        .1;
    let list = call.strip_prefix('(').unwrap_or_else(|| panic!("{text}"));
    let mut depth = 0;
    let end = list.find(|c| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        depth < 0
    });
    list[..end.unwrap()].split(", ").collect()
}

/// System V passes numbers and integers in registers of their own; the
/// callee's C++ symbol says in which order it declares them (`order.cpp`,
/// whose calls the lists are).
#[test]
fn arguments_go_in_the_order_the_callee_s_symbol_declares() {
    let clause = "floating-point arguments are listed after integer arguments";
    let gcc = Fixture::of("order_gcc.so");
    for flags in [&[][..], &["--readable"]] {
        // `F` for the number, digits for a constant, `_` for another value.
        for (function, callee, list) in [
            ("calls_blend", "blend", &["_", "_", "F", "7", "_", "9"][..]),
            // `this` and the address of the result come first.
            ("calls_turn", "Dial::turn", &["_", "F", "_"]),
            ("calls_large", "large", &["_", "F", "_"]),
            (
                "calls_eight",
                "eight",
                &["F", "_", "0xc", "0xd", "0xe", "0xf", "0x10", "0x11", "0x12"],
            ),
            ("calls_unread", "unread", &["0x15", "F", "_"]),
            // Of the import nothing but its name is known.
            ("calls_built", "Far::Far", &["_", "_", "F", "\"far\""]),
        ] {
            let text = gcc.shown(function, flags);
            let passed = passed(&text, callee);
            assert_eq!(passed.len(), list.len(), "{text}");
            for (argument, expected) in passed.iter().zip(list) {
                let number = argument.contains("/*float*/") || argument.contains("/*double*/");
                assert_eq!(number, *expected == "F", "{argument}: {text}");
                if !["F", "_"].contains(expected) {
                    assert!(argument.contains(expected), "{expected}: {text}");
                }
            }
            assert!(!text.contains(clause), "{text}");
        }
    }
}

/// What a symbol leaves open stays as the registers have it, and the text says
/// so: whether a member function is static, how many arguments follow `...`,
/// where the parts of an object go, which number is on the stack, and whether
/// another library's function, or one that only saves the register of a
/// further argument, takes the address of its result.
#[test]
fn an_order_the_symbol_leaves_open_is_not_made_up() {
    let clause = "floating-point arguments are listed after integer arguments; their positions are not known";
    let gcc = Fixture::of("order_gcc.so");
    for (function, callee) in [
        ("calls_fixed", "Dial::fixed"),
        // `lazy` never reads its last parameter: a leftover would look so.
        ("calls_lazy", "Dial::lazy"),
        ("calls_many", "many"),
        ("calls_held", "held"),
        ("calls_nine", "nine"),
        ("calls_distant", "distant"),
        // `fill` pushes RDX, which holds none of its parameters.
        ("calls_fill", "fill"),
        ("calls_after", "after"),
    ] {
        let text = gcc.text(function);
        // `?` stands for arguments that are not known.
        let mut passed = passed(&text, callee);
        passed.retain(|argument| *argument != "?");
        let number = |argument: &&str| argument.contains("/*float*/");
        assert!(passed.iter().any(number), "{text}");
        assert!(passed.iter().is_sorted_by_key(number), "{text}");
        assert!(text.contains(clause), "{text}");
    }
}
