//! Values a caller keeps over a call in a register its convention does not
//! preserve, on `tests/fixtures/float_kept`: the compiler knows that the
//! callee leaves the register alone, and the text reads the same value
//! after the call as before it.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

/// The complete text of `function`, without comments and white space.
fn text(store: &std::path::Path, image: &str, function: &str) -> String {
    let answer = exports::decompile(store, &format!("float_kept/{image}"), function, &[]);
    let body = exports::body(&answer);
    assert_eq!(answer["status"], "complete", "{image} {function}:\n{body}");
    assert!(!body.contains("unknown_"), "{image} {function}:\n{body}");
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
    out.replace("_mm_cvtss_f32((__m128)xmm0)", "xmm0")
        .replace("_mm_cvtss_f32((__m128)xmm1)", "xmm1")
        .split_whitespace()
        .collect()
}

#[track_caller]
fn has(text: &str, wanted: &str) {
    assert!(text.contains(wanted), "{wanted}\nin {text}");
}

/// `v / (size_of(v) + more * 10.0f)`: `v`, computed before the call, and
/// the parameter stay in registers.
#[test]
fn a_number_stays_in_its_register_over_a_call() {
    let store = fixtures::Scratch::new("float_kept_share");
    let pe = text(&store.0, "kept.dll", "share");
    has(&pe, "floatv1=(float)(int32_t)*rcx;");
    has(
        &pe,
        "(__float_bits(v1));return__float_bits(v1/(v2+xmm1*10.0f));",
    );
    let elf = text(&store.0, "kept.so", "share");
    has(&elf, "floatv1=(float)(int32_t)*rdi;");
    has(&elf, "return__float_bits(v1/(xmm0*10.0f+v2));");
}

/// The callee takes nothing and returns a constant; the parameter compared
/// with it is the caller's.
#[test]
fn a_parameter_stays_over_a_call_that_takes_nothing() {
    let store = fixtures::Scratch::new("float_kept_bounded");
    let pe = text(&store.0, "kept.dll", "bounded");
    has(&pe, "if(xmm1!=v1)return__float_bits(xmm1*rcx->field_c);");
}

/// `both(x, unit->power) * y - x`: the callee calls `size_of`, and neither
/// writes the registers that hold `x` and `y`.
#[test]
fn a_callee_that_calls_a_leaf_keeps_what_both_leave() {
    let store = fixtures::Scratch::new("float_kept_nested");
    has(
        &text(&store.0, "kept.dll", "nested"),
        "return__float_bits(v1*xmm2-xmm1);",
    );
    has(
        &text(&store.0, "kept.so", "nested"),
        "return__float_bits(v1*xmm1-xmm0);",
    );
}

/// The product is in EAX before the call to a function that returns
/// nothing, and is what the caller returns: neither nothing nor what the
/// callee returns.
#[test]
fn a_result_made_before_a_call_is_returned() {
    let store = fixtures::Scratch::new("float_kept_taken");
    let elf = text(&store.0, "kept.so", "taken");
    has(&elf, "uint64_tv1=*rdi*rsi;");
    has(&elf, "(rdi);returnv1;}");
}

/// `count` is tested after a call to a function that uses XMM0 and leaves
/// EAX alone: the test reads what `tally` returned.
#[test]
fn a_result_tested_after_another_call_is_the_first_call_s() {
    let store = fixtures::Scratch::new("float_kept_counted");
    let pe = text(&store.0, "kept.dll", "counted");
    has(&pe, "uint32_tv1=sub_");
    has(&pe, "if((int32_t)v1<=0)returnrcx[3];returnxmm1;}");
}

/// `clear(unit); return SLOT();`: the address is taken after the call and is
/// the result, on every path or on one of them.
#[test]
fn the_address_of_the_return_address_is_a_result() {
    let store = fixtures::Scratch::new("float_kept_slot");
    for (image, unit, other) in [("kept.dll", "rcx", "rdx"), ("kept.so", "rdi", "rsi")] {
        let slot = text(&store.0, image, "slot");
        has(&slot, "uint64_tslot(");
        has(&slot, &format!("({unit});returnrsp;}}"));
        has(
            &text(&store.0, image, "slot_or"),
            &format!("({unit});if(*{unit}!=0)return{other};returnrsp;}}"),
        );
    }
}

/// `settle` returns nothing: RAX holds the RSP its prologue copied there to
/// save registers, and the callee leaves it alone.
#[test]
fn what_a_prologue_leaves_in_rax_is_no_result() {
    let store = fixtures::Scratch::new("float_kept_settle");
    let pe = text(&store.0, "kept.dll", "settle");
    has(&pe, "voidsettle(");
    assert!(!pe.contains("return") && !pe.contains("rsp"), "{pe}");
}
