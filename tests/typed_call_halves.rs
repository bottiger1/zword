//! The low half of the `double` a call returns, taken as a `float`, on
//! `tests/fixtures/typed_call_halves` (see its README): the call is not that
//! number, in either view, and a call read whole still is.

use std::path::Path;
use std::process::Command;

#[path = "common/native_fixtures.rs"]
mod fixtures;

fn zword(store: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .args(args)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{args:?}: {stdout}");
    stdout
}

/// The default and the readable text of `functions` in `image`, with the debug
/// information loaded where `typed`.
fn texts(image: &str, typed: bool, functions: &[&str]) -> Vec<(String, String)> {
    let stem = image.replace('.', "-");
    let scratch = fixtures::Scratch::new(&format!("typed-call-halves-{stem}-{typed}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/typed_call_halves");
    let place = |name: &str| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let path = place(image);
    let store = scratch.0.join("store");
    if let Some(name) = image.strip_suffix(".dll").filter(|_| typed) {
        zword(
            &store,
            &["types-load", &path, &place(&format!("{name}.pdb"))],
        );
    } else if typed {
        zword(&store, &["types-load", &path]);
    }
    let shown = |function: &str, view: &[&str]| {
        let mut args = vec!["decompile", &path, function, "--text"];
        args.extend(view);
        zword(&store, &args)
    };
    functions
        .iter()
        .flat_map(|&function| [(function, &[][..]), (function, &["--readable"][..])])
        .map(|(function, view)| (function.to_owned(), shown(function, view)))
        .collect()
}

/// The variable types `text` gives the result of a call of `callee` to
/// (`v1 = broad(..)` with `float v1;` above is a `float` too).
fn given(text: &str, callee: &str) -> Vec<String> {
    let call = format!(" = {callee}(");
    text.lines()
        .filter_map(|line| line.trim().split_once(&call))
        .map(|(place, _)| match place.split_once(' ') {
            Some((ty, _)) => ty.to_owned(),
            None => (text.lines())
                .find_map(|line| {
                    let (ty, name) = line.trim().strip_suffix(';')?.split_once(' ')?;
                    (name == place).then(|| ty.to_owned())
                })
                .unwrap_or_default(),
        })
        .collect()
}

/// The callee is called as a statement, and XMM0 is read after it.
fn assert_apart(function: &str, text: &str, callee: &str) {
    assert_eq!(given(text, callee), Vec::<String>::new(), "{text}");
    let at = (text.find(&format!("    {callee}("))).unwrap_or_else(|| panic!("{function}: {text}"));
    let read = text[at..].find("__result_xmm0()");
    assert!(read.is_some_and(|read| read < 160), "{function}: {text}");
}

/// `memcpy` of 4 of the 8 bytes: compilers store or multiply XMM0's low lane.
#[test]
fn the_low_half_of_a_stated_double_is_read_after_the_call() {
    for image in ["halves.dll", "halves.so"] {
        let functions = ["half_broad", "scaled_broad", "half_cos", "scaled_cos"];
        for (function, text) in texts(image, true, &functions) {
            let (_, callee) = function.split_once('_').unwrap();
            assert_apart(&function, &text, callee);
        }
    }
}

/// `value = k > 3 ? low(broad(..)) : narrow(..)`: the other call is a `float`.
#[test]
fn one_variable_takes_a_half_and_a_float() {
    for (function, text) in texts("halves.dll", true, &["either"]) {
        assert_apart(&function, &text, "broad");
        assert_eq!(given(&text, "narrow"), ["float"], "{text}");
        assert!(
            text.contains("v1 = _mm_cvtss_f32((__m128)__result_xmm0());"),
            "{text}"
        );
    }
}

/// The C library's name a symbol gives the callee states its result where
/// nothing else does.
#[test]
fn a_library_name_states_the_width_without_types() {
    for (function, text) in texts("halves.so", false, &["scaled_cos"]) {
        assert_apart(&function, &text, "cos");
    }
}

/// Calls read as wide as the callee's result are that result.
#[test]
fn a_result_read_whole_stays_with_its_call() {
    for image in ["halves.dll", "halves.so"] {
        let functions = ["whole_wide", "whole_sin", "whole_narrow", "whole_sinf"];
        for (function, text) in texts(image, true, &functions) {
            let (_, callee) = function.split_once('_').unwrap();
            let number = if callee == "narrow" || callee == "sinf" {
                "float v1"
            } else {
                "double v1"
            };
            // The readable view may leave the variable out.
            let places = [number, "body->part", "body->mass"];
            assert!(
                (places.iter()).any(|place| text.contains(&format!("    {place} = {callee}("))),
                "{function}: {text}"
            );
            assert!(!text.contains("__result_xmm0"), "{function}: {text}");
        }
    }
}

/// Each half is read after the call that leaves it, whatever call stands before
/// that one (`tick(1); value = low(chosen(..));`), and also where the variable
/// has a value already (a loop's second call).
#[test]
fn each_half_belongs_to_the_call_it_follows() {
    let functions = [
        ("in_switch", "chosen("),
        ("in_arm", "either("),
        ("in_loop", "again("),
    ];
    for image in ["order_c1.dll", "order_c2.dll", "order_g1.so", "order_g2.so"] {
        for (at, (function, text)) in texts(image, true, &functions.map(|(name, _)| name))
            .iter()
            .enumerate()
        {
            let (_, callee) = functions[at / 2];
            let what = format!("{image} {function}: {text}");
            assert!(!text.contains(" = tick("), "{what}");
            assert!(!text.contains("= if"), "{what}");
            let body: Vec<&str> = (text.lines())
                .skip_while(|line| !line.ends_with(") {") || !line.contains(function))
                .skip(1)
                .collect();
            let mut calls = 0;
            for (index, line) in body.iter().enumerate() {
                let Some(from) = line.find(callee) else {
                    continue;
                };
                calls += 1;
                // The call is a statement of its own, and what follows it is
                // the read: on the next line, in the default view also on the
                // same one.
                assert!(line[..from].trim().is_empty(), "{what}");
                let readable = at % 2 == 1;
                let same = line[from..].contains("__result_xmm0()");
                assert!(!(readable && same), "{what}");
                assert!(
                    same || body[index + 1].contains("__result_xmm0()"),
                    "{what}"
                );
            }
            assert!(calls > 0, "{what}");
        }
    }
}

/// The same where the text declares the variables together (`float v1, v2;`):
/// the `float` function is still read whole, no `double` one is.
#[test]
fn variables_declared_together_take_no_double_either() {
    for image in ["pairs_c1.dll", "pairs_c2.dll", "pairs_g1.so", "pairs_g2.so"] {
        let mut together = false;
        for (function, text) in texts(image, true, &["in_cases", "in_sum"]) {
            let what = format!("{image} {function}: {text}");
            together |= text.contains("float v1, v2");
            for wide in ["wide_one(", "wide_two("] {
                assert!(!text.contains(&format!(" = {wide}")), "{what}");
            }
            if function == "in_sum" {
                assert!(text.matches(" = slim_two(").count() >= 2, "{what}");
            }
        }
        // What the two images are here for.
        if ["pairs_c2.dll", "pairs_g2.so"].contains(&image) {
            assert!(together, "{image}");
        }
    }
}

/// `y = k & 1 ? t : low(deep(..))` is an `if` of one line in the text: the call
/// and the read both stand under its condition.
#[test]
fn a_half_behind_a_condition_is_read_there() {
    for image in ["arms_c1.dll", "arms_c2.dll", "arms_g1.so", "arms_g2.so"] {
        for (function, text) in texts(image, true, &["one_armed"]) {
            assert_apart(&function, &text, "deep");
            for line in text.lines().filter(|line| line.contains("deep(")) {
                let guarded = line.trim_start().starts_with("if (");
                assert!(
                    !guarded || line.contains(") { deep(") && line.ends_with(" }"),
                    "{line}\n{text}"
                );
            }
            assert_eq!(
                text.matches('{').count(),
                text.matches('}').count(),
                "{text}"
            );
        }
    }
}

/// Without types the callee's own code says how wide its result is: 8 bytes,
/// of which these callers keep 4.
#[test]
fn a_callee_that_leaves_a_double_gives_no_float() {
    for (image, function) in [
        ("arms_c1.dll", "one_armed"),
        ("arms_c2.dll", "one_armed"),
        ("halves.dll", "half_broad"),
        ("halves.dll", "scaled_broad"),
        ("order_c1.dll", "in_arm"),
        ("order_c2.dll", "in_arm"),
    ] {
        for (_, text) in texts(image, false, &[function]) {
            assert!(!text.contains(" = sub_"), "{image} {text}");
            assert!(text.contains("__result_xmm0()"), "{image} {text}");
        }
    }
    // The readable view joins the two where the callee has a name, marked.
    for (image, function, callee) in [
        ("arms_g1.so", "one_armed", "deep"),
        ("pairs_g2.so", "in_sum", "wide_two"),
        ("halves.so", "scaled_broad", "broad"),
    ] {
        for (_, text) in texts(image, false, &[function]) {
            let joined = format!(" = {callee}(");
            for line in text.lines().filter(|line| line.contains(&joined)) {
                assert!(line.ends_with(" /*~*/;"), "{line}\n{text}");
            }
        }
    }
}

/// A function whose own instructions leave a `float` at every return gives one,
/// one that leaves a `double` returns it whatever the callers take.
#[test]
fn a_float_the_function_leaves_is_inferred_as_one() {
    for (function, ty) in [
        ("slim_one", "float"),
        ("slim_two", "float"),
        ("wide_one", "double"),
        ("wide_two", "double"),
    ] {
        for (_, text) in texts("pairs_g2.so", false, &[function]) {
            let line = format!("// return type: inferred {ty} (");
            assert!(text.contains(&line), "{text}");
            assert!(text.contains(&format!("\n{ty} {function}(")), "{text}");
        }
    }
}

/// `sink(k, tailed(body, k))` copies XMM0 to the next argument, and `use_halved`
/// keeps 4 bytes: neither says that the result, which another function's call
/// left, is a `float`.
#[test]
fn a_result_handed_on_or_halved_is_no_float() {
    for image in ["handed_c1.dll", "handed_c2.dll"] {
        for (callee, ty) in [
            ("tailed", "double"),
            ("pointed", "double"),
            ("signs", "double"),
            ("halved", "double"),
            ("slim", "float"),
        ] {
            let caller = texts(image, false, &[&format!("use_{callee}")]);
            // The callee is the first function the text names.
            let caller = &caller[1].1;
            let at = caller.find("sub_").unwrap_or_else(|| panic!("{caller}"));
            let digits = caller[at + 4..].split('(').next().unwrap();
            for (_, text) in texts(image, false, &[&format!("0x{digits}")]) {
                let header = text
                    .lines()
                    .find(|line| line.contains(&format!("sub_{digits}(")) && line.ends_with('{'))
                    .unwrap_or_else(|| panic!("{text}"));
                assert!(!text.contains("inferred float"), "{callee}: {text}");
                // The default view claims no type where only the callers tell.
                assert!(
                    header.starts_with(&format!("{ty} ")) || header.starts_with("/*?*/ "),
                    "{callee}: {text}"
                );
                assert!(ty == "float" || !header.contains("float sub_"), "{text}");
            }
        }
    }
}
