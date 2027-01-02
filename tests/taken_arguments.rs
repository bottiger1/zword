//! Arguments a callee takes although its name, or the first instructions of
//! its code, say otherwise, on `tests/fixtures/taken_arguments`: C built by
//! MSVC and gcc, its source beside it. The expected lists are the source's
//! calls, in the registers the calling convention gives their parameters.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    file: &'static str,
    store: PathBuf,
}

impl Fixture {
    fn of(file: &'static str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            file,
            // The store refuses redirected roots.
            store: std::env::temp_dir().canonicalize().unwrap().join(format!(
                "zword-taken-arguments-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )),
        }
    }

    fn text(&self, function: &str, flags: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .arg("decompile")
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/taken_arguments")
                    .join(self.file),
            )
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

    /// The complete default text of `function` has each of `parts`.
    fn check(&self, function: &str, parts: &[&str]) {
        let text = self.text(function, &[]);
        assert!(!text.contains("// partial"), "{}: {text}", self.file);
        for part in parts {
            assert!(text.contains(part), "{} {part}: {text}", self.file);
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store);
    }
}

/// The items of the list that opens at the end of the last `head` in `text`.
fn list_after<'a>(text: &'a str, head: &str) -> Vec<&'a str> {
    let start = text.rfind(head).unwrap_or_else(|| panic!("{head}: {text}")) + head.len();
    let mut items = Vec::new();
    let (mut depth, mut from) = (0, start);
    for (at, byte) in text.bytes().enumerate().skip(start) {
        match byte {
            b'(' => depth += 1,
            b')' if depth == 0 => {
                items.push(text[from..at].trim());
                return items;
            }
            b')' => depth -= 1,
            b',' if depth == 0 => {
                items.push(text[from..at].trim());
                from = at + 1;
            }
            _ => {}
        }
    }
    panic!("{head}: {text}")
}

/// `roundf(float, int)`, `trunc(const double *, double)` and
/// `atol(const char *, long)` of a program's own library: the C library's
/// functions of these names have one parameter, and the name alone does not
/// say that these are they. The gcc image defines them itself, the MSVC one
/// imports them from a library of the program.
#[test]
fn a_library_s_name_takes_no_argument_away() {
    let gcc = Fixture::of("taken_gcc.so");
    gcc.check("calls_roundf", &["rdi * 2), /*float*/ "]);
    gcc.check("calls_trunc", &["trunc(rdi + 0x20, /*double*/ "]);
    gcc.check("calls_atol", &["atol(rdi + 1, rsi * 2)"]);
    for file in ["taken.dll", "taken_avx.dll"] {
        let msvc = Fixture::of(file);
        msvc.check("calls_roundf", &["roundf(/*float*/ ", "rdx * 2)"]);
        msvc.check("calls_trunc", &["trunc(rcx + 0x20, /*double*/ "]);
        msvc.check("calls_atol", &["atol(rcx + 1, rdx * 2)"]);
        // The same through functions that only jump to the import.
        msvc.check("linked_roundf", &["roundf(/*float*/ ", "rdx * 2)"]);
        msvc.check("linked_trunc", &["trunc(rcx + 0x20, /*double*/ "]);
        msvc.check("linked_atol", &["atol(rcx + 1, ", "rdx * 2)"]);
    }
}

/// `late(sum, d, f * 2.0f, f)` calls a leaf that leaves the register of its
/// last number alone, and only then reads it. GCC keeps `sum` in RCX over
/// the call of `late` for the addition after it: only a possible argument.
#[test]
fn a_number_read_after_a_call_that_keeps_it_is_an_argument() {
    Fixture::of("taken_gcc.so").check(
        "gives_late",
        &[", /*xmm2*/ xmm1 /* rsi, rdx, rcx=v1? */) /* arguments"],
    );
    Fixture::of("taken.dll").check("gives_late", &[", /*float*/ xmm2) /* arguments"]);
}

/// `prepare(self, i, table)` calls a chain of three functions before it
/// hands `table` on to the one that reads it.
#[test]
fn a_parameter_handed_on_after_a_chain_of_calls_is_an_argument() {
    Fixture::of("taken.dll").check("hands_table", &["(rcx, rdx, r8);"]);
    Fixture::of("taken_gcc.so").check("hands_table", &["prepare(rdi, rsi, rdx"]);
}

/// `above(x, 1.0f)`, whose code uses the three-operand AVX instructions.
#[test]
fn a_number_an_avx_instruction_reads_is_an_argument() {
    for file in ["taken.dll", "taken_avx.dll"] {
        Fixture::of(file).check("calls_above", &["(/*float*/ xmm0, /*float*/ 1.0f "]);
    }
    let text = Fixture::of("taken_gcc.so").text("calls_above", &[]);
    assert!(text.contains("/*float*/ xmm0, /*float*/ 1.0f "), "{text}");
}

/// `many(p, n * 2, last)` reads `last` after more than 64 blocks.
#[test]
fn a_register_read_at_the_end_of_a_long_body_is_an_argument() {
    Fixture::of("taken_gcc.so").check("calls_many", &["many(rdi, rsi * 2, rdx)"]);
    for file in ["taken.dll", "taken_avx.dll"] {
        Fixture::of(file).check("calls_many", &["(rcx, rdx * 2, r8)"]);
    }
}

/// `handle(number + 1)` passes one argument. The text of `handle` lists
/// more parameters: registers its own variables share with what it received
/// where it calls a function that ignores them. Where a list is shorter
/// than the parameters the callee's text has, it says that there may be more.
#[test]
fn a_list_shorter_than_the_callee_s_parameters_is_marked() {
    for file in ["taken.dll", "taken_avx.dll", "taken_gcc.so"] {
        let fixture = Fixture::of(file);
        let text = fixture.text("calls_handle", &[]);
        let before = text.find(" + 1").unwrap();
        let open = text[..before].rfind(['(', ')']).unwrap();
        let head = &text[..=open];
        let name = head[..open]
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap();
        let passed = list_after(&text, &format!("{name}("));
        let callee = fixture.text(&name.replace("sub_", "0x"), &[]);
        let parameters = list_after(&callee, &format!(" {name}("));
        assert!(
            passed.len() >= parameters.len() || passed.contains(&"?"),
            "{file}: {passed:?} {parameters:?}\n{text}\n{callee}"
        );
    }
}

/// `one(s)` takes one argument. The registers behind it hold what this
/// function received or a value kept over the call, because `leaf` and `one`
/// touch neither: they are no arguments, and make no parameters.
#[test]
fn a_register_an_earlier_call_left_alone_is_no_parameter() {
    let header = "uint64_t calls_one(uint64_t rdi) {";
    let fixture = Fixture::of("carried_gcc.so");
    fixture.check("calls_one", &[header, " one(v1)"]);
    let twice = "uint64_t calls_one_twice(uint64_t rdi) {";
    fixture.check("calls_one_twice", &[twice, " one(v1)"]);
    let fixture = Fixture::of("carried.dll");
    fixture.check("calls_one", &["uint64_t calls_one(uint64_t rcx) {"]);
    let twice = "uint64_t calls_one_twice(uint64_t rcx) {";
    fixture.check("calls_one_twice", &[twice]);
}

/// `two(s, m)`: `m` stands in its register since the function's entry, over
/// the call of `leaf`, and `two` reads it.
#[test]
fn a_register_an_earlier_call_left_alone_stays_where_the_callee_reads_it() {
    let header = "uint64_t calls_two(uint64_t rdi, uint64_t rsi) {";
    Fixture::of("carried_gcc.so").check("calls_two", &[header, " two(v1, rsi"]);
    let header = "uint64_t calls_two(uint64_t rcx, uint64_t rdx) {";
    Fixture::of("carried.dll").check("calls_two", &[header, "(v1, rdx)"]);
}

/// `scale` takes one pointer. `before` stands in the register of a fourth
/// argument (MSVC) or a third number (gcc) over its call, for the caller
/// alone, and `x` and `y` stay where they came in: they are the parameters.
#[test]
fn a_number_kept_over_a_call_is_no_argument() {
    let dll = Fixture::of("kept_float.dll").text("0x180001030", &[]);
    let so = Fixture::of("kept_float_gcc.so").text("keeps_over", &[]);
    for (text, call, numbers, others) in [
        (&dll, " sub_180001070(rcx)", ["xmm1", "xmm2"], ["rdx", "r8"]),
        (&so, " scale(rdi)", ["xmm0", "xmm1"], ["rsi", "rdx"]),
    ] {
        assert!(!text.contains("// partial"), "{text}");
        assert!(text.contains(call), "{text}");
        let header = text.lines().find(|line| line.ends_with(") {")).unwrap();
        assert!(numbers.iter().all(|name| header.contains(name)), "{text}");
        assert!(others.iter().all(|name| !text.contains(name)), "{text}");
    }
}

/// `mix` reads the same register: the number is its argument.
#[test]
fn a_number_kept_over_a_call_stays_where_the_callee_reads_it() {
    for (file, function, call) in [
        ("kept_float.dll", "0x180001000", " sub_180001050(rcx, "),
        ("kept_float_gcc.so", "hands_and_keeps", " mix(rdi, "),
    ] {
        let text = Fixture::of(file).text(function, &[]);
        let line = text.lines().find(|line| line.contains(call));
        let line = line.unwrap_or_else(|| panic!("{text}"));
        let arguments = line.split_once(call).unwrap().1;
        let arguments = arguments.split(", ").count();
        assert_eq!(arguments, 3, "{text}");
        assert!(!line.contains('?'), "{text}");
    }
}

/// `early(Pair{y, y + 151.5f}, n)` passes both numbers in XMM0: the call
/// shows the whole register, its numbers in the order of its lanes. A callee
/// that takes one `float` is shown that.
#[test]
fn a_structure_of_two_floats_is_shown_whole() {
    let fixture = Fixture::of("pair_gcc.so");
    for (function, call) in [("calls_early", " early(rdi"), ("calls_late", " late(rdi")] {
        let text = fixture.text(function, &[]);
        let line = text.lines().find(|line| line.contains(call));
        let line = line.unwrap_or_else(|| panic!("{function}: {text}"));
        assert!(!text.contains("// partial"), "{text}");
        assert!(line.contains("/*xmm0*/ "), "{line}");
        assert!(line.contains("151.5f"), "{line}");
        assert!(line.contains("_mm_unpacklo_ps("), "{line}");
    }
    let text = fixture.text("calls_single", &[]);
    assert!(
        text.contains(" single(rdi, /*float*/ xmm0 + 151.5f"),
        "{text}"
    );
}

/// `kept_result.cpp`, g++ -O2: a constant set before a call of a function
/// that writes only XMM0 is what the caller returns, and what the callee has
/// in RAX is never its result; the second float of a pair belongs to the
/// argument; arguments pushed below an indexed array are listed.
#[test]
fn a_result_and_arguments_beside_a_call_are_the_callers() {
    let kept = Fixture::of("kept_result_gcc.so");
    let text = kept.text("constant", &[]);
    assert!(!text.contains("return note("), "{text}");
    assert_eq!(text.matches("return 3;").count(), 2, "{text}");
    let text = kept.text("counted", &[]);
    assert!(text.contains("return /*?*/ note_two("), "{text}");
    assert!(
        text.contains("unknown (RAX as it was before a call that does not write it"),
        "{text}"
    );
    kept.check(
        "takes_high",
        &["high(rdi, /*xmm0*/ _mm_unpacklo_ps(xmm0, xmm1))"],
    );
    // Two floats, not the pairs `high` takes.
    let text = kept.text("stores_both", &[]);
    assert_eq!(text.matches("/*float*/").count(), 2, "{text}");
    let text = kept.text("indexed", &[]);
    assert!(text.contains("(7, 1, 2, 3, 4, 5, v2, 0x4d)"), "{text}");
    let text = kept.text("joined", &[]);
    assert!(text.contains("(7, 1, 2, 3, 4, 5, rsi, "), "{text}");
    let text = kept.text("loaded", &[]);
    assert!(!text.contains("return note("), "{text}");
    assert!(text.contains("\n    note(rdi, /*float*/ xmm1);"), "{text}");
    // RDX after a call holds nothing known: the list says there is more.
    let text = kept.text("passes_second", &[]);
    assert!(
        text.contains("sum(1, ?)") || text.contains("sum(1, __result_rdx())"),
        "{text}"
    );
}
