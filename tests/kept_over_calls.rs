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
    assert!(text.contains("(?, /*double*/ rsi->field_8"), "{text}");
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
