//! What calls through a pointer are shown to pass, on
//! `tests/fixtures/member_calls`, the source beside it.

use std::path::Path;
use std::process::Command;

fn zword(arguments: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// `(j->*j->overflow)(extra + j->used)` passes the object and one number.
/// The type of the member says so: what R8 still holds of the line before is
/// no argument.
#[test]
fn a_pointer_to_a_member_function_says_what_its_call_passes() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/member_calls");
    let store = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("zword-member-calls-{}", std::process::id()));
    let (image, debug) = (fixtures.join("job.dll"), fixtures.join("job.pdb"));
    let (image, store) = (image.to_str().unwrap(), store.to_str().unwrap());
    zword(&[
        "types-load",
        image,
        debug.to_str().unwrap(),
        "--store",
        store,
    ]);
    let call = |view: &[&str]| {
        let mut arguments = vec!["decompile", image, "need", "--text", "--store", store];
        arguments.extend(view);
        let text = zword(&arguments).replace("(uint32_t)", "");
        // The store the source makes stays.
        assert!(text.contains("j->total = "), "{text}");
        let call = text.lines().find(|line| line.contains("overflow("));
        call.unwrap_or_else(|| panic!("{text}")).to_owned()
    };
    let readable = call(&["--readable"]);
    assert!(
        readable.contains("j->overflow(j, extra + j->used)"),
        "{readable}"
    );
    // The exact text lists the register, and says that it is doubtful.
    let exact = call(&[]);
    assert!(
        exact.contains("j->overflow(j, extra + j->used, /*?*/ v1)"),
        "{exact}"
    );
    std::fs::remove_dir_all(store).unwrap();
}

/// `j->table->ready(j)` passes the object alone, where RDX or R8 holds what
/// the other way out of the function computes with. Without a prototype
/// nothing tells that from an argument, so it is marked. What was made for
/// the call alone is not, nor what the other way only tests against zero or
/// moves to the place where another callee takes it.
#[test]
fn what_another_way_uses_is_a_doubtful_argument_of_an_unknown_callee() {
    let image = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/member_calls/job.dll");
    for (function, calls) in [
        ("left", &["(rcx, /*?*/ v1)"][..]),
        // The parameter is handed on, or left where it was: as before.
        ("since", &["(rcx, rdx, /*?*/ v2)"]),
        ("room", &["(rcx, v1 - rcx->field_8)"]),
        ("resize", &["(rcx, v3 ", "(rcx, v1, v3 "]),
    ] {
        let text = zword(&[
            "decompile",
            image.to_str().unwrap(),
            function,
            "--no-pdb",
            "--readable",
            "--text",
        ]);
        let shown: Vec<&str> = (text.lines())
            .filter(|line| line.contains(")(rcx, "))
            .collect();
        assert_eq!(shown.len(), calls.len(), "{text}");
        for (shown, passed) in shown.iter().zip(calls) {
            assert!(shown.contains(passed), "{function}: {shown}");
        }
    }
}

/// `m->read((unsigned)now)` passes `now` with its upper half zero, and
/// `m->count(&j->total)` the address of a member. The class says that both
/// methods take one number: no mark, and the values as they are. So does
/// `m->scaled(by)`, where XMM1 holds a number the function received.
#[test]
fn what_a_virtual_method_declares_is_no_doubtful_argument() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/member_calls");
    let store = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("zword-virtual-calls-{}", std::process::id()));
    let (image, debug) = (fixtures.join("job.dll"), fixtures.join("job.pdb"));
    let (image, store) = (image.to_str().unwrap(), store.to_str().unwrap());
    zword(&[
        "types-load",
        image,
        debug.to_str().unwrap(),
        "--store",
        store,
    ]);
    let text = |function: &str, view: &[&str]| {
        let mut arguments = vec!["decompile", image, function, "--text", "--store", store];
        arguments.extend(view);
        zword(&arguments)
    };
    for view in [&["--readable"][..], &[]] {
        let wide = text("wide", view);
        assert!(wide.contains("->read(m, "), "{wide}");
        assert!(!wide.contains("/*?*/"), "{wide}");
        // Declared signed, the variable would hand on its sign.
        assert!(
            wide.contains("(uint32_t)v1)") || !wide.contains(" int32_t v1"),
            "{wide}"
        );
        let place = text("place", view);
        assert!(place.contains("->count(m, "), "{place}");
        assert!(!place.contains("/*?*/"), "{place}");
    }
    let scale = text("scale", &["--readable"]);
    assert!(scale.contains("->scaled(m, v1)"), "{scale}");
    let untyped = zword(&["decompile", image, "scale", "--no-pdb", "--text"]);
    assert!(untyped.contains(", /*?*/ v1 /* or xmm1 */)"), "{untyped}");
    assert!(
        text("place", &["--readable"]).contains("->count(m, &j->total)"),
        "{}",
        text("place", &["--readable"])
    );
    // A prototype with a number in the second place says that it is XMM1's.
    // `all` is called directly and does not read its pointer: a compiler that
    // sees both functions need not load it, and the doubt stays.
    for view in [&["--readable"][..], &[]] {
        let turned = text("turned_from", view);
        assert!(
            turned.contains("->turn(d, v1, /*float*/ from[1])"),
            "{turned}"
        );
        let told = text("told", view);
        // The PDB names the register's variable, in the readable view.
        let next = if view.is_empty() { "v2" } else { "next" };
        let all = format!("all(/*?*/ {next} /* or xmm0 */)");
        assert!(told.contains(&all), "{told}");
    }
    let untyped = |function: &str| zword(&["decompile", image, function, "--no-pdb", "--text"]);
    let turned = untyped("turned_from");
    assert!(turned.contains("/*?*/ rdx /* or xmm1=v1 */"), "{turned}");
    let told = untyped("told");
    assert!(told.contains(" /* or xmm0 */)"), "{told}");
    std::fs::remove_dir_all(store).unwrap();
}

/// `tests/fixtures/typed_pointers` without its debug information: what the
/// result of the pointer called is said to be. `forwarded` returns that of
/// `search` as it is, which a jump to a function without one is as well.
#[test]
fn a_called_parameter_has_the_result_its_caller_reads() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/typed_pointers");
    for (image, search) in [("pointers.dll", "rdx"), ("pointers.so", "rsi")] {
        let image = fixtures.join(image);
        // Under System V `ignored` leaves what `search` returned in RAX,
        // where nothing says that it returns none itself.
        let ignored = if search == "rdx" {
            " void"
        } else {
            "/*?*/ auto"
        };
        for (function, result) in [
            ("by_parameter", " uint64_t"),
            ("forwarded", "/*?*/ auto"),
            ("ignored", ignored),
        ] {
            let text = zword(&[
                "decompile",
                image.to_str().unwrap(),
                function,
                "--text",
                "--readable",
            ]);
            let pointer = format!("{result} (*{search})(");
            assert!(text.contains(&pointer), "{function}: {text}");
            assert!(text.contains(") /*~*/)"), "{function}: {text}");
        }
    }
}
