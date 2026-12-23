//! Results a function leaves in RAX over its last call, on
//! `tests/fixtures/result_kept`: the compiler knows that the callee leaves
//! RAX alone, and the text returns what the function made, not a result of
//! the callee.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

/// The complete text of `function`, without comments and white space.
fn text(store: &std::path::Path, image: &str, function: &str) -> String {
    let answer = exports::decompile(store, &format!("result_kept/{image}"), function, &[]);
    let body = exports::body(&answer);
    assert_eq!(answer["status"], "complete", "{image} {function}:\n{body}");
    let mut out = String::new();
    for line in body.lines() {
        let mut rest = line.split("//").next().unwrap();
        while let Some(start) = rest.find("/*") {
            out.push_str(&rest[..start]);
            let end = rest[start..].find("*/").expect("a closed comment");
            rest = &rest[start + end + 2..];
        }
        out.push_str(rest);
    }
    out.split_whitespace().collect()
}

#[track_caller]
fn has(text: &str, wanted: &str) {
    assert!(text.contains(wanted), "{wanted}\nin {text}");
}

/// Where the order stands: the first parameter of each convention.
const IMAGES: [(&str, &str); 3] = [
    ("kept.dll", "rcx"),
    ("small.dll", "rcx"),
    ("kept.so", "rdi"),
];

/// `return id * 5;` after `log_next(3);`, which makes a call itself and
/// returns nothing.
#[test]
fn a_result_made_before_the_last_call_is_returned() {
    let store = fixtures::Scratch::new("result_kept_nested");
    for (image, order) in IMAGES {
        let text = text(&store.0, image, "over_nested");
        has(&text, &format!("uint64_tv1=*{order}*5;sub_"));
        // The arguments of a callee without a prototype are inferred.
        has(&text, "(3");
        has(&text, ");returnv1;}");
    }
}

/// `return next;` after `log_price(order);`, which writes XMM0: `next` is
/// made for the return alone.
#[test]
fn a_callee_that_uses_xmm0_does_not_hide_the_result() {
    let store = fixtures::Scratch::new("result_kept_float");
    has(
        &text(&store.0, "kept.dll", "over_float"),
        "uint64_tv1=*rcx+7;sub_",
    );
    has(
        &text(&store.0, "kept.so", "over_float"),
        "uint64_tv1=rdi->field_0+7;sub_",
    );
    for image in ["kept.dll", "kept.so"] {
        has(&text(&store.0, image, "over_float"), ";returnv1;}");
    }
}

/// The result of `total` is returned after another call.
#[test]
fn the_result_of_an_earlier_call_is_returned() {
    let store = fixtures::Scratch::new("result_kept_call");
    for (image, _) in IMAGES {
        let text = text(&store.0, image, "from_call");
        has(&text, "uint64_tv1=sub_");
        has(&text, "returnv1;}");
    }
}

/// One path ends in `log_next(3); return id;`, the other in
/// `log_order(4, more); return id + 1;`.
#[test]
fn each_path_returns_what_it_made() {
    let store = fixtures::Scratch::new("result_kept_either");
    for image in ["kept.dll", "small.dll"] {
        let text = text(&store.0, image, "either");
        has(&text, "uint32_tv1=*rcx*5;if((int32_t)rdx<=3){sub_");
        has(&text, "returnv1+1;}sub_");
        has(&text, "(3);returnv1;}");
    }
}

/// The parameter kept in RAX is what the callee leaves there.
#[test]
fn a_pointer_kept_over_a_call_is_read_after_it() {
    let store = fixtures::Scratch::new("result_kept_read");
    for (image, order) in IMAGES {
        let text = text(&store.0, image, "read_after");
        has(&text, &format!("(4,5);return{order}[1];}}"));
    }
}

/// `stored` and `stored_call` return nothing. The code of MSVC is that of
/// functions that return what they stored; GCC ends no such function in a
/// jump. The text claims no type, and in GCC's code the value stored is no
/// result.
#[test]
fn a_function_that_returns_nothing_claims_no_result() {
    let store = fixtures::Scratch::new("result_kept_stored");
    for (image, _) in IMAGES {
        for function in ["stored", "stored_call"] {
            let answer =
                exports::decompile(&store.0, &format!("result_kept/{image}"), function, &[]);
            let body = exports::body(&answer);
            assert!(
                body.contains("// return type: unknown (RAX, or void"),
                "{image} {function}:\n{body}"
            );
            assert!(!body.contains("\nuint64_t "), "{image} {function}:\n{body}");
            if image == "kept.so" {
                assert!(!body.contains("return /*?*/ v"), "{function}:\n{body}");
                assert!(body.contains("/* tail call */"), "{function}:\n{body}");
            }
        }
    }
}

/// `return cost(order);`: XMM0 holds the result of the last call, not RAX
/// that of the first.
#[test]
fn the_result_of_the_last_call_is_handed_on() {
    let store = fixtures::Scratch::new("result_kept_handed_on");
    let elf = text(&store.0, "kept.so", "handed_on");
    has(&elf, "autohanded_on(");
    has(&elf, "returnsub_");
}

/// `return id;` after `halve(more);`, whose result is not used: `id` is
/// loaded for the return alone.
#[test]
fn a_loaded_result_stays_over_a_callee_that_returns_a_number() {
    let store = fixtures::Scratch::new("result_kept_convert");
    for (image, order) in IMAGES {
        let text = text(&store.0, image, "over_convert");
        has(&text, &format!("uint64_tv1=*{order};*{order}=9;sub_"));
        has(&text, ";returnv1;}");
    }
}

/// `mark(order)` leaves XMM0 alone and takes RCX, the one place of its first
/// argument: `price`, kept in XMM0 over the call, is none. `same(..)` takes
/// no RCX and returns the argument it finds in XMM0, which the text shows.
#[test]
fn a_number_kept_over_a_call_that_takes_a_pointer_is_no_argument() {
    let store = fixtures::Scratch::new("result_kept_mark");
    for image in ["kept.dll", "small.dll"] {
        let kept = text(&store.0, image, "over_mark");
        has(&kept, "floatv1=rcx[2];sub_");
        has(&kept, "(rcx);returnv1+xmm2;}");
        let through = text(&store.0, image, "through");
        has(&through, "floatv1=xmm1*rcx[2];sub_");
        has(&through, "(v1);returnv1+xmm2;}");
    }
}

/// `blend` returns nothing: RAX holds the RSP its prologue copied there to
/// save registers, though no call follows. `blend_slot` and `stored_slot`
/// return that address.
#[test]
fn a_prologue_copy_is_no_result_without_a_call() {
    let store = fixtures::Scratch::new("result_kept_blend");
    for image in ["kept.dll", "small.dll"] {
        let blend = text(&store.0, image, "blend");
        has(&blend, "voidblend(");
        assert!(
            !blend.contains("return") && !blend.contains("rsp"),
            "{blend}"
        );
        for function in ["blend_slot", "stored_slot"] {
            has(&text(&store.0, image, function), "returnrsp;}");
        }
    }
}

/// `return cost(order);` and `return halve(id);` after a `volatile` read
/// whose value is not used: MSVC ends both in a jump. The callee leaves its
/// result in XMM0; RAX holds what was read.
#[test]
fn a_value_read_before_a_jump_does_not_rule_out_the_callee_s_number() {
    let store = fixtures::Scratch::new("result_kept_flush");
    // `/O1` puts the body of `cost` into its caller.
    for (image, function) in [
        ("kept.dll", "flush_cost"),
        ("kept.dll", "flush_halve"),
        ("small.dll", "flush_halve"),
    ] {
        let answer = exports::decompile(&store.0, &format!("result_kept/{image}"), function, &[]);
        let body = exports::body(&answer);
        let line = body
            .lines()
            .find(|line| line.starts_with("// return type: unknown ("))
            .unwrap_or_else(|| panic!("{image} {function}:\n{body}"));
        assert!(
            line.contains("or XMM0 from sub_") && !line.contains("void"),
            "{image} {function}:\n{body}"
        );
    }
}

/// `x` arrives in XMM1, which the loop reads. The header declares it, or
/// the text is partial and says why. The loop swaps `x` and `y` and nothing
/// uses either afterwards: a text without them leaves nothing out.
#[test]
fn a_text_that_reads_an_undeclared_xmm_register_is_partial() {
    let store = fixtures::Scratch::new("result_kept_swapped");
    for image in ["kept.dll", "small.dll"] {
        let answer = exports::decompile(&store.0, &format!("result_kept/{image}"), "swapped", &[]);
        let body = exports::body(&answer);
        let header = body
            .lines()
            .find(|line| line.contains(" swapped("))
            .expect("a header");
        let declared = header.contains(" xmm1");
        if !body.contains("xmm") {
            assert!(
                !body.contains("float") && !body.contains("0.5f"),
                "{image}:\n{body}"
            );
            assert_eq!(answer["status"], "complete", "{image}:\n{body}");
            continue;
        }
        let said = body.contains(
            "// partial: xmm1 is read before the code sets it, and no recovered parameter \
             carries it",
        );
        assert_eq!(said, !declared, "{image}:\n{body}");
        let status = if declared { "complete" } else { "partial" };
        assert_eq!(answer["status"], status, "{image}:\n{body}");
    }
}
