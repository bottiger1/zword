//! Places of an argument list a symbol leaves open: on
//! `tests/fixtures/open_places`, built by g++ and MSVC, the source beside it.
//! Headers and calls of one function agree, and list what the ABI passes.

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
                .join("tests/fixtures/open_places")
                .join(file),
            // The store refuses redirected roots.
            store: std::env::temp_dir().canonicalize().unwrap().join(format!(
                "zword-open-places-{}-{}",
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

/// The registers the definition declares.
fn parameters(text: &str) -> Vec<&str> {
    let header = text
        .lines()
        .find(|line| line.ends_with(") {") && !line.starts_with([' ', '/', '}']))
        .or_else(|| text.lines().find(|line| line.ends_with(") {")))
        .unwrap_or_else(|| panic!("{text}"));
    let list = header.split_once('(').unwrap().1;
    list.trim_end_matches(") {")
        .split(", ")
        .map(|parameter| parameter.rsplit([' ', '*']).next().unwrap())
        .collect()
}

/// The line of `text` that calls `callee`, its closing remark cut.
fn call<'a>(text: &'a str, callee: &str) -> &'a str {
    let call = format!("{callee}(");
    let line = text
        .lines()
        .find(|line| line.starts_with(' ') && line.contains(&call))
        .unwrap_or_else(|| panic!("{text}"));
    &line[line.find(&call).unwrap()..]
}

/// `ns::one(unsigned long)` and the static `S::stat(int)` take one
/// parameter; their symbols do not say that there is no `this`. RSI holds
/// what the caller received, or a product it stored: the callees do not
/// read it.
#[test]
fn a_register_in_the_place_of_a_this_is_only_possible() {
    let gcc = Fixture::of("places_gcc.so");
    let text = gcc.text("asks_one");
    assert!(call(&text, "ns::one").starts_with("ns::one(rdi)"), "{text}");
    assert_eq!(parameters(&text), ["rdi", "xmm0"], "{text}");
    let text = gcc.text("asks_static");
    assert!(call(&text, "S::stat").starts_with("S::stat(rdi)"), "{text}");
    // `open` hands its registers to code nobody knows: RSI stays, marked.
    let text = gcc.text("asks_open");
    let list = call(&text, "ns::open");
    assert!(list.starts_with("ns::open(rdi, /*?*/ "), "{text}");
    // A member function has a `this`, and reads both.
    let text = gcc.text("asks_member");
    assert!(
        call(&text, "S::member").starts_with("S::member(rdi, rsi + 1)"),
        "{text}"
    );
}

/// The base-object variant of a constructor `Mid` inherits from its virtual
/// base takes `this` and the VTT: the most derived object calls `Base`, and
/// GCC leaves the parameters out. `Side` inherits from a plain base (another
/// one is virtual), and takes all.
#[test]
fn an_inheriting_constructor_of_a_virtual_base_takes_no_parameters() {
    let gcc = Fixture::of("places_gcc.so");
    let mid = "_ZN3MidCI24BaseEiiii";
    assert_eq!(parameters(&gcc.text(mid)), ["rdi", "rsi"]);
    let text = gcc.text("_ZN4Low1C2Eii");
    assert!(
        call(&text, "Mid::Base").starts_with("Mid::Base(rdi, (uint64_t)rsi + 8)"),
        "{text}"
    );
    assert_eq!(parameters(&text), ["rdi", "rsi", "rdx", "rcx"], "{text}");
    let side = "_ZN4SideCI24BaseEiiii";
    assert_eq!(
        parameters(&gcc.text(side)),
        ["rdi", "rsi", "rdx", "rcx", "r8", "r9"]
    );
    let text = gcc.text("_ZN6Under1C2Eii");
    assert!(
        call(&text, "Side::Base").starts_with("Side::Base(rdi, (uint64_t)rsi + 8, rdx, 7, 3, 4)"),
        "{text}"
    );
}

/// Overloads print alike: `alike(long)` gets one argument, `alike(long,
/// long)` ignores the second it has. The clause tells by the address (from
/// `nm`) which of them it means.
#[test]
fn a_callee_is_named_by_its_address_where_another_has_its_name() {
    let text = Fixture::of("places_gcc.so").text("asks_alike");
    assert!(text.contains("alike(rdi->field_18)"), "{text}");
    assert!(text.contains("alike(rdi->field_8, v1)"), "{text}");
    let after = text.split_once("ignored by the callee): alike@0x");
    let after = after.unwrap_or_else(|| panic!("{text}")).1;
    assert!(after.starts_with("1200 rsi\n"), "{text}");
}

/// `asks(unsigned char, u64, short)` takes three integers. What `joined`
/// leaves in the registers of a fourth place is its own float parameter on
/// one path and a temporary on the other (XMM3), and a leftover (R9): no
/// argument, only possible ones.
#[test]
fn a_temporary_joined_with_a_parameter_is_no_float_argument() {
    let text = Fixture::of("joined.dll").text("joined");
    let call = text.lines().find(|line| line.contains("return asks("));
    let call = call.unwrap_or_else(|| panic!("{text}"));
    assert!(!call.contains("/*float*/"), "{call}");
    assert!(!call.contains("/*xmm3*/"), "{call}");
    assert!(call.contains("/* r9="), "{call}");
}

/// A call of a variadic function says in AL how many XMM registers it uses.
/// Where the list shows fewer, `?` stands for the rest: `hands_on` passes its
/// own `d` on in XMM0. With AL = 0 there is no number.
#[test]
fn a_number_handed_on_to_a_variadic_function_is_marked() {
    let gcc = Fixture::of("numbers_gcc.so");
    let call = |name: &str| {
        let text = gcc.text(name);
        let line = text
            .lines()
            .find(|line| !line.starts_with("//") && line.contains("ns::va("));
        line.unwrap_or_else(|| panic!("{text}")).trim().to_owned()
    };
    for name in ["hands_on", "hands_on_first"] {
        let line = call(name);
        assert!(line.contains(", ?") || line.contains("xmm0"), "{line}");
    }
    let line = call("no_number");
    assert!(!line.contains(", ?") && !line.contains("xmm"), "{line}");
    let line = call("one_number");
    assert!(line.contains("2.5") && !line.contains(", ?"), "{line}");
}

/// The code loads three numbers for the call. The callee ignores them and
/// leaves XMM2 alone, but nothing else reads what was loaded there.
#[test]
fn every_number_loaded_for_a_call_is_shown() {
    let text = Fixture::of("numbers_gcc.so").text("three_loaded");
    let call = text.lines().find(|line| line.contains("ignores"));
    let call = call.unwrap_or_else(|| panic!("{text}"));
    let places = ["10.0", "53.0", "47.0"].map(|number| call.find(number));
    assert!(places.iter().all(Option::is_some), "{call}");
    assert!(places.is_sorted(), "{call}");
}

/// `ignores(short, double, u64, short, double)` does not read its `double`
/// in XMM1, and passes a `float` in XMM1 itself: RDX is a parameter of
/// neither function, and no call of `ignores` has it.
#[test]
fn a_float_the_callee_ignores_is_no_integer_register() {
    let text = Fixture::of("places.dll").text("passes");
    let list = text
        .lines()
        .find(|line| line.contains("(0xac, "))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(list.contains("(0xac, /*double*/ 755.0"), "{text}");
    assert!(list.contains(", 0x206, 0x13e, "), "{text}");
    assert_eq!(parameters(&text), [""], "{text}");
    assert!(!text.contains("rdx"), "{text}");
}
