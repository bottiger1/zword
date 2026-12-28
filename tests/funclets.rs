//! What the readable text says of the code MSVC compiles from a part of a
//! function: a `catch` or `__finally` block, the filter of an `__except`, and
//! what runs when an exception leaves a scope of it. The expected text follows
//! from the source, `tests/fixtures/funclets`, and the addresses of its
//! exported functions.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

/// The line that says it, and the declaration after it, of the funclets at
/// `rows`.
fn check(image: &str, rows: &[(&str, &str, &str)]) {
    let store = fixtures::Scratch::new(&format!("funclets_{}", &image[9..12]));
    for (address, says, declared) in rows {
        let answer = exports::decompile(&store.0, image, address, &["--readable"]);
        let text = answer["pseudocode"].as_str().unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let at = lines.iter().position(|line| line == says);
        let at = at.unwrap_or_else(|| panic!("{image} {address}: {text}"));
        assert!(
            lines[at + 1].starts_with(declared),
            "{image} {address}: {text}"
        );
    }
}

#[test]
fn a_funclet_names_the_function_it_is_a_part_of() {
    check(
        "funclets/fh4.dll",
        &[
            // caught_and_rethrown: `throw;` is never left.
            (
                "0x180001cc0",
                "// The catch (...) block of sub_180001010",
                "void sub_180001cc0() {",
            ),
            // caught_twice: the inner block, named by the outer one's data.
            (
                "0x180001ce0",
                "// The catch (...) block of sub_180001020",
                "uint64_t sub_180001ce0() {",
            ),
            (
                "0x180001d10",
                "// The catch (Fault&) block of sub_180001020, whose frame is rdx",
                "uint64_t sub_180001d10(",
            ),
            // caught_type
            (
                "0x180001d40",
                "// The catch (const Fault&) block of sub_180001040, whose frame is rdx",
                "uint64_t sub_180001d40(",
            ),
            // filtered, finished
            (
                "0x180001d90",
                "// The filter of an __except of sub_180001090",
                "uint64_t sub_180001d90() {",
            ),
            (
                "0x180001db0",
                "// A __finally block of sub_1800010a0",
                "/*?*/ void sub_180001db0() {",
            ),
        ],
    );
}

#[test]
fn a_funclet_with_the_tables_of_its_function_is_a_part_of_it() {
    check(
        "funclets/fh3.dll",
        &[
            (
                "0x180001cf0",
                "// The catch (...) block of sub_180001010",
                "void sub_180001cf0() {",
            ),
            (
                "0x180001d10",
                "// The catch (Fault&) block of sub_180001030, whose frame is rdx",
                "uint64_t sub_180001d10(",
            ),
            (
                "0x180001d36",
                "// The catch (...) block of sub_180001030",
                "uint64_t sub_180001d36() {",
            ),
            (
                "0x180001d60",
                "// The catch (const Fault&) block of sub_180001050, whose frame is rdx",
                "uint64_t sub_180001d60(",
            ),
            // cleaned_up: the destructor of `guard`.
            (
                "0x180001d90",
                "// Run when an exception leaves a scope of sub_180001080, whose frame is rdx",
                "void /*~*/ sub_180001d90(",
            ),
        ],
    );
}

/// The functions themselves say nothing of the kind.
#[test]
fn a_function_with_a_catch_is_no_part_of_another() {
    let store = fixtures::Scratch::new("funclets_whole");
    for name in ["caught_type", "cleaned_up", "finished", "risky"] {
        let answer = exports::decompile(&store.0, "funclets/fh4.dll", name, &["--readable"]);
        let text = answer["pseudocode"].as_str().unwrap();
        assert!(!text.contains(" of sub_"), "{text}");
    }
}
