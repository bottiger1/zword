//! Values GCC keeps in argument registers over calls of functions that leave
//! them alone, and results in XMM0 and XMM1 of which one is a parameter: on
//! `tests/fixtures/kept_over_calls`, the source beside it. A call lists what
//! the source passes it, and a return hands back what the source returns.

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
                .join("tests/fixtures/kept_over_calls")
                .join(file),
            // The store refuses redirected roots.
            store: std::env::temp_dir().canonicalize().unwrap().join(format!(
                "zword-kept-over-calls-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )),
        }
    }

    /// With the types of its debug information loaded.
    fn typed(file: &str) -> Self {
        let fixture = Self::of(file);
        let mut load = Command::new(env!("CARGO_BIN_EXE_zword"));
        load.env("ZWORD_SYMBOL_PATH", "")
            .arg("types-load")
            .arg(&fixture.image);
        if file.ends_with(".dll") {
            load.arg(fixture.image.with_extension("pdb"));
        }
        let output = load.arg("--store").arg(&fixture.store).output().unwrap();
        assert!(
            output.status.success(),
            "{file}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        fixture
    }

    fn text(&self, function: &str) -> String {
        self.view(function, &["--no-pdb"])
    }

    fn view(&self, function: &str, flags: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .arg("decompile")
            .arg(&self.image)
            .args([function, "--text"])
            .args(flags)
            .arg("--store")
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

/// What the call of `callee` lists, without comments and conversions.
fn arguments(text: &str, callee: &str) -> Vec<String> {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.starts_with("//"))
        .collect();
    let body = lines.join("\n");
    let mut code = String::new();
    let mut rest = body.as_str();
    while let Some((before, after)) = rest.split_once("/*") {
        code.push_str(before);
        rest = after.split_once("*/").unwrap().1;
    }
    code.push_str(rest);
    let at = code
        .find(&format!("{callee}("))
        .unwrap_or_else(|| panic!("no call of {callee}: {text}"));
    let (mut depth, mut list) = (0, vec![String::new()]);
    for c in code[at + callee.len()..].chars() {
        match c {
            '(' | ')' => {
                depth += if c == '(' { 1 } else { -1 };
                if depth == 0 {
                    break;
                }
            }
            ',' if depth == 1 => list.push(String::new()),
            _ => list.last_mut().unwrap().push(c),
        }
    }
    list.iter().map(|item| item.trim().to_owned()).collect()
}

/// The variable `text` gives the value of the expression `value`.
fn holding(text: &str, value: &str) -> String {
    text.lines()
        .find_map(|line| {
            let (left, right) = line.split_once(" = ")?;
            (right == format!("{value};")).then(|| left.rsplit(' ').next().unwrap().to_owned())
        })
        .unwrap_or_else(|| panic!("nothing holds {value}: {text}"))
}

fn complete(text: &str) {
    assert!(!text.contains("// partial"), "{text}");
}

/// `scaled(plain(a, b), d[1])` loads `d[1]` before the first call, whose code
/// neither reads nor writes XMM0.
#[test]
fn a_double_kept_over_a_call_goes_to_the_call_that_reads_it() {
    let kept = Fixture::of("kept.so");
    for (name, first) in [("after_plain", "plain"), ("after_behind", "behind")] {
        let text = kept.text(name);
        complete(&text);
        let value = holding(&text, "rdx[1]");
        assert!(!arguments(&text, first).contains(&value), "{text}");
        assert_eq!(arguments(&text, "scaled").last(), Some(&value), "{text}");
    }
    let text = kept.text("two_kept");
    complete(&text);
    let value = holding(&text, "rdx[1]");
    let other = holding(&text, "(float)rdx[2]");
    assert_eq!(arguments(&text, "plain"), ["rdi", "rsi"], "{text}");
    assert_eq!(arguments(&text, "mixed")[1..], [value, other], "{text}");
}

/// The other way round: a callee that reads the register is given it, and so
/// is one whose code is not known.
#[test]
fn a_double_the_first_call_reads_stays_its_argument() {
    let kept = Fixture::of("kept.so");
    let text = kept.text("read_by_both");
    complete(&text);
    let value = holding(&text, "rsi[1]");
    assert_eq!(arguments(&text, "looks"), ["rdi", &value], "{text}");
    assert_eq!(arguments(&text, "scaled").last(), Some(&value), "{text}");
    let text = kept.text("unknown_callee");
    assert!(text.contains("(?, /*double*/ rsi[1]"), "{text}");
}

/// `whole(alone(a), b, c)`: `b` and `c` wait in RSI and RDX.
#[test]
fn integers_kept_over_a_call_are_none_of_its_arguments() {
    let text = Fixture::of("kept.so").text("integers_kept");
    complete(&text);
    assert_eq!(arguments(&text, "alone"), ["rdi"], "{text}");
    assert_eq!(arguments(&text, "whole")[1..], ["rsi", "rdx"], "{text}");
}

/// `return (struct pair){ low, -0.0 };` finds `low` in XMM0 and leaves it
/// there: no instruction names the register, and it is half of the result.
#[test]
fn a_parameter_left_in_its_register_is_half_of_a_result() {
    let kept = Fixture::of("kept.so");
    for (name, parameters, second) in [
        ("kept_low", "(uint128_t xmm0) {", "__double_bits(-0.0"),
        (
            "kept_first",
            "(uint128_t xmm0, double xmm1) {",
            "__double_bits(xmm1 + xmm1)",
        ),
    ] {
        let text = kept.text(name);
        complete(&text);
        assert!(text.contains(&format!("{name}{parameters}")), "{text}");
        let returned = text
            .lines()
            .find(|line| line.trim_start().starts_with("return "))
            .unwrap_or_else(|| panic!("no result: {text}"));
        assert!(returned.contains("{ /*xmm0*/ xmm0, "), "{text}");
        assert!(returned.contains(second), "{text}");
    }
    let text = kept.text("both_new");
    assert!(text.contains("__double_bits(xmm0 + 1.25"), "{text}");
    assert!(text.contains("__double_bits(2.5"), "{text}");
}

/// The source passes `counted` three values, and the third comes back as the
/// second half of its result: GCC loads 77 into RDX, which nothing writes
/// before the caller reads it. The prototype says the same.
#[test]
fn an_argument_the_callee_hands_back_is_passed() {
    let handed = Fixture::typed("handed.so");
    let text = handed.text("second_of");
    assert_eq!(arguments(&text, "counted")[1..], ["5", "0x4d"], "{text}");
    assert!(!text.contains("the call shows"), "{text}");
    let text = handed.text("both_of");
    let value = holding(&text, "(uint64_t)a[1]");
    let list = arguments(&text, "counted");
    assert_eq!((list.len(), &list[2]), (3, &value), "{text}");
    assert!(!text.contains("the call shows"), "{text}");
    let text = handed.text("same_and_one");
    let value = holding(&text, "q[1]");
    assert_eq!(arguments(&text, "same"), ["p", &value], "{text}");
    // Neither of the two is taken for the other.
    let text = handed.text("same_twice");
    assert_eq!(arguments(&text, "same"), ["p", "y"], "{text}");
}

/// `down` hands `c` to itself alone and `skips` ignores `x`, so the caller
/// finds both in their registers after the call. They were passed all the
/// same: in R8 and XMM1 by MSVC, in RDX and XMM0 by GCC.
#[test]
fn an_argument_the_caller_reads_again_is_passed() {
    for file in ["handed.so", "handed.dll"] {
        let handed = Fixture::typed(file);
        let text = handed.text("down_and_add");
        let list = arguments(&text, "down");
        assert_eq!(list.len(), 3, "{file}: {text}");
        assert!(!text.contains("the call shows"), "{file}: {text}");
        assert!(text.contains(&format!(" {} = ", list[2])), "{file}: {text}");
        let text = handed.text("skipped");
        let value = holding(&text, "q[1]");
        assert_eq!(arguments(&text, "skips"), ["p", &value], "{file}: {text}");
        let text = handed.text("same_and_one");
        assert_eq!(arguments(&text, "same").len(), 2, "{file}: {text}");
    }
}

/// `takes(plain(a, b), d[1])`: `plain` has two parameters, and the number in
/// XMM0 is no third one.
#[test]
fn a_value_that_waits_for_the_next_call_is_not_passed() {
    let handed = Fixture::typed("handed.so");
    let text = handed.text("waits");
    let value = holding(&text, "d[1]");
    assert_eq!(arguments(&text, "plain").len(), 2, "{text}");
    assert_eq!(arguments(&text, "takes").last(), Some(&value), "{text}");
}

/// Without types the machine code does not say whether the registers pass
/// anything, and the text says so.
#[test]
fn without_types_a_kept_register_is_a_possible_argument() {
    let handed = Fixture::of("handed.so");
    let text = handed.text("second_of");
    assert!(text.contains("counted(rdi, 5 /* rdx=0x4d? */)"), "{text}");
    let text = handed.text("same_and_one");
    let value = holding(&text, "rsi[1]");
    assert!(
        text.contains(&format!("same(rdi /* xmm0={value}? */)")),
        "{text}"
    );
    let text = handed.text("waits");
    let value = holding(&text, "rdx[1]");
    assert!(
        text.contains(&format!("plain(rdi, rsi /* xmm0={value}? */)")),
        "{text}"
    );
}

/// The parameters in the header of `function`.
fn parameters(text: &str, function: &str) -> Vec<String> {
    let name = format!("{function}(");
    let header = text
        .lines()
        .find(|line| !line.starts_with(' ') && line.contains(&name) && line.contains(") {"))
        .unwrap_or_else(|| panic!("no header: {text}"));
    let list = &header[header.find(&name).unwrap() + name.len()..header.find(") {").unwrap()];
    list.split(", ")
        .map(|parameter| parameter.replace("long long", "ll"))
        .collect()
}

/// RDX, which the caller of `two` left there, is scratch to the function
/// `two` calls while `p` waits in RCX: no argument of that call and no
/// parameter of `two`. Debug information lists every parameter: a register
/// that a call only may pass adds none, whatever the call shows.
#[test]
fn a_scratch_register_before_a_kept_one_is_no_parameter() {
    let source: [(&str, &[&str]); 4] = [
        ("two", &["ll *p", "ll b"]),
        ("three", &["ll *p", "ll b", "double x"]),
        ("four", &["ll *p", "double x", "ll b"]),
        ("five", &["ll *p", "int i", "ll a", "ll b"]),
    ];
    for image in ["scratch-o2.so", "scratch-o3.so", "scratch.dll"] {
        let fixture = Fixture::typed(image);
        for view in [&["--no-pdb"][..], &["--no-pdb", "--readable"]] {
            for (function, declared) in source {
                let text = fixture.view(function, view);
                assert_eq!(
                    parameters(&text, function),
                    declared,
                    "{image} {view:?}: {text}"
                );
            }
        }
        for view in [&["--no-types"][..], &["--no-types", "--readable"]] {
            for (function, count) in [("two", 2), ("three", 3), ("four", 3)] {
                let text = fixture.view(function, view);
                assert_eq!(
                    parameters(&text, function).len(),
                    count,
                    "{image} {view:?}: {text}"
                );
                if function == "two" && !image.ends_with(".dll") {
                    let passed = arguments(&text, "second_kept");
                    assert_eq!(passed.len(), 2, "{image} {view:?}: {text}");
                }
            }
        }
    }
    // What the header leaves out and the text still names is said.
    let text = Fixture::typed("scratch-o2.so").text("five");
    if text.contains("*/ xmm0") {
        assert!(text.contains("xmm0 read as the caller left it"), "{text}");
    }
}

/// `fade` takes two arguments and no number; one of its paths leaves XMM0
/// as it came in. The result of `scale` still there, which the caller has
/// read, is no proven argument of `fade`.
#[test]
fn a_result_left_in_a_number_register_is_no_proven_argument() {
    for image in ["guessed-o2.so", "guessed-o3.so"] {
        for fixture in [Fixture::of(image), Fixture::typed(image)] {
            for view in [&["--no-pdb"][..], &["--no-types", "--readable"]] {
                for function in ["stored", "compared"] {
                    let text = fixture.view(function, view);
                    let passed = arguments(&text, "fade");
                    assert_eq!(passed.len(), 2, "{image} {view:?}: {text}");
                    assert_eq!(
                        parameters(&text, function).len(),
                        2,
                        "{image} {view:?}: {text}"
                    );
                }
            }
        }
    }
}

/// `u5` passes `d4` four values and `u6` passes `d5` four. What stands in
/// the registers after those is the callers' own: marked where the callee's
/// code does not say, said to be unread where it does, and no parameter of
/// the caller.
#[test]
fn registers_past_the_source_arguments_are_marked() {
    for image in ["marks-o2.so", "marks-o3.so"] {
        for fixture in [Fixture::of(image), Fixture::typed(image)] {
            for view in [&[][..], &["--readable"]] {
                let text = fixture.view("u5", view);
                assert_eq!(parameters(&text, "u5").len(), 2, "{image}: {text}");
                // Two integers, the marked rest, then the two numbers.
                let (_, passed) = text.split_once("d4(").unwrap();
                let (integers, numbers) = passed.split_once("/*double*/").unwrap();
                let proven = integers
                    .split_terminator(", ")
                    .filter(|argument| !argument.starts_with("/*?*/"))
                    .count();
                assert_eq!(proven, 2, "{image} {view:?}: {text}");
                assert!(numbers.contains("/*float*/"), "{image} {view:?}: {text}");

                let text = fixture.view("u6", view);
                assert_eq!(parameters(&text, "u6").len(), 2, "{image}: {text}");
                assert!(
                    arguments(&text, "d5").len() == 4 || view.is_empty(),
                    "{image} {view:?}: {text}"
                );
                assert!(
                    text.contains("the callee does not use") && text.contains("d5 r8"),
                    "{image} {view:?}: {text}"
                );
            }
        }
    }
}

/// `same(get())` where `same` returns its argument has no instruction for it:
/// the number `get` returned is what `same` is given, as its prototype says.
/// `tick` leaves the same register alone and takes nothing.
#[test]
fn a_number_an_earlier_call_returned_is_passed_on() {
    let same = Fixture::typed("same.dll");
    for flags in [&["--no-pdb", "--readable"][..], &["--no-pdb"]] {
        for (function, callee) in [
            ("level", "same"),
            ("level_wide", "same_wide"),
            ("level_kept", "same"),
        ] {
            let text = same.view(function, flags);
            assert_eq!(arguments(&text, callee), ["v1"], "{text}");
            assert!(!text.contains("the prototype has"), "{text}");
        }
        for function in ["level_ticked", "level_unread"] {
            let text = same.view(function, flags);
            assert!(text.contains(" tick();"), "{text}");
        }
    }
    // Without the prototype it is no more than possible, and only where
    // something reads the number after the call.
    let same = Fixture::of("same.dll");
    let text = same.text("level");
    assert!(text.contains("(/* xmm0=v1? */)"), "{text}");
    complete(&text);
    assert!(!same.text("level_unread").contains("xmm0="));
}

/// With `/GL` and `/LTCG` cl does not load an argument the callee ignores:
/// XMM0 holds what an earlier call returned, and the call says that its
/// argument is not known. `same` returns the number it was given, so it was
/// given what XMM0 holds before and after it.
#[test]
fn a_number_a_callee_ignores_is_not_what_an_earlier_call_returned() {
    let ignored = Fixture::typed("ignored.dll");
    for flags in [&["--no-pdb", "--readable"][..], &["--no-pdb"]] {
        for (function, callee, calls) in [
            ("store", "igf", 1),
            ("two", "igf", 2),
            ("two", "igr", 1),
            ("wide", "igd", 1),
        ] {
            let text = ignored.view(function, flags);
            let note = format!(
                "{callee}(/* xmm0=v1? */) /* the prototype has 1 parameters; the call shows 0 */"
            );
            assert_eq!(text.matches(&note).count(), calls, "{text}");
            assert_eq!(text.matches(&format!("{callee}(")).count(), calls, "{text}");
        }
        let text = ignored.view("right", flags);
        assert_eq!(arguments(&text, "same"), ["v1"], "{text}");
        assert!(!text.contains("the prototype has"), "{text}");
    }
}

/// GCC -O2 moves `b = 0` of the loop to a cold part with an unwind row of
/// its own, a function's, and jumps to it with the stack as at entry. The
/// part jumps back into the loop, whose variables are in registers no call
/// passes. So `b = 0` stands in the loop and nothing is called there but what
/// the source calls. A function's last call stays one.
#[test]
fn a_cold_part_that_comes_back_is_no_tail_call() {
    let cold = Fixture::of("cold.so");
    for flags in [&["--no-pdb", "--readable"][..], &["--no-pdb"]] {
        let text = cold.view("loop", flags);
        complete(&text);
        assert!(!text.contains("tail call"), "{text}");
        assert!(!text.contains("loop_cold("), "{text}");
        assert_eq!(text.matches("return ").count() - 1, 2, "{text}");
        assert!(text.contains(" = 0;\n"), "{text}");
        let text = cold.view("tail", flags);
        complete(&text);
        assert!(text.contains("return mix("), "{text}");
        assert!(text.contains("; /* tail call */"), "{text}");
    }
}

/// The image is stripped and built without alignment, and each of the five
/// functions writes rax before it jumps to a function only it enters. That
/// function never comes back, so it is called: its own text has its catch
/// clauses, its cleanup, and what the view cannot show of it. `f_end` and what
/// it calls both end in the same import.
#[test]
fn a_function_with_one_caller_is_no_part_of_it() {
    let own = Fixture::of("own.so");
    for flags in [&["--no-pdb", "--readable"][..], &["--no-pdb"]] {
        for (function, calls) in [
            ("f_try", 2),
            ("f_guard", 1),
            ("f_flags", 1),
            ("f_long", 1),
            ("f_end", 2),
        ] {
            let text = own.view(function, flags);
            complete(&text);
            assert_eq!(text.matches("/* tail call").count(), calls, "{text}");
            let steps = usize::from(function == "f_end");
            assert_eq!(text.matches("step(").count(), steps, "{text}");
            for inside in ["leave(", "__opaque", "long double"] {
                assert!(!text.contains(inside), "{text}");
            }
        }
    }
}
