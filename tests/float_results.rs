//! Results and arguments in XMM registers, on the MSVC build of
//! `tests/fixtures/float_results`: the expected text follows from the source
//! and from what cl.exe leaves in the registers.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGE: &str = "float_results/msvc_o2.dll";

fn text(store: &std::path::Path, function: &str) -> String {
    exports::body(&exports::decompile(store, IMAGE, function, &[]))
}

/// One path hands back the first parameter, one what a callee returned, one a
/// constant and one what the function computed: all of it is shown.
#[test]
fn a_result_only_some_paths_compute_is_returned() {
    let store = fixtures::Scratch::new("float_results_join");
    let text = text(&store.0, "join_paths");
    assert!(text.contains(" double join_paths("), "{text}");
    assert!(!text.contains("is not rendered"), "{text}");
    assert!(!text.contains("return;"), "{text}");
    assert!(text.contains("v1 = xmm0;"), "{text}");
    assert!(text.contains("xmm0 / "), "{text}");
    // Four rounds of `q * table_a[i] + 0.25`.
    assert_eq!(text.matches("+ 0.25").count(), 3, "{text}");
    assert_eq!(text.matches("v1 = 0.25 ").count(), 1, "{text}");
    for entry in ["g_180004000", "g_180004008", "g_180004010", "g_180004018"] {
        assert!(text.contains(&format!("* {entry}")), "{entry}\n{text}");
    }
}

/// A comparison reads the field the function also returns.
#[test]
fn a_loaded_number_that_is_compared_is_returned() {
    let store = fixtures::Scratch::new("float_results_weight");
    let text = text(&store.0, "item_weight");
    assert!(text.contains("float item_weight("), "{text}");
    // The three ends share one return; each path sets the value first.
    assert_eq!(text.matches("return v1;").count(), 1, "{text}");
    assert!(!text.contains("return;"), "{text}");
    for value in ["v1 = xmm1;", "v1 = v2;", "v1 = xmm1 * rcx[2] + 1.0f"] {
        assert!(text.contains(value), "{value}\n{text}");
    }
}

/// What a store or a comparison left in XMM0 is no result.
#[test]
fn a_number_made_for_a_store_is_no_result() {
    let store = fixtures::Scratch::new("float_results_none");
    let count = text(&store.0, "count_and_store");
    assert!(count.contains("uint64_t count_and_store("), "{count}");
    assert!(count.contains(") + 3;"), "{count}");
    let only = text(&store.0, "only_store");
    assert!(only.contains("void only_store("), "{only}");
    assert!(!only.contains("return"), "{only}");
}

/// A callee that keeps XMM0 leaves its argument there: no result.
#[test]
fn a_number_handed_to_a_callee_is_no_result() {
    let store = fixtures::Scratch::new("float_results_handed");
    for function in ["hand_over", "hand_over_last"] {
        let text = text(&store.0, function);
        assert!(text.contains(&format!("void {function}(")), "{text}");
        assert!(!text.contains("    return "), "{text}");
        assert!(
            text.contains("any code that only computes it is left out"),
            "{text}"
        );
    }
}

/// Two arguments with one value are loaded once and copied: XMM1 passes
/// the first of them, not the leftover the switch read in RDX.
#[test]
fn a_number_copied_to_the_next_register_is_an_argument_too() {
    let store = fixtures::Scratch::new("float_results_copied");
    let text = text(&store.0, "make_shape");
    let one = "/*float*/ 1.0f /* 0x180003158 */";
    assert_eq!(
        text.matches(&format!("(rcx, {one}, {one}")).count(),
        2,
        "{text}"
    );
    // The calls whose second parameter is an integer keep it.
    assert!(
        text.contains("(rcx, (uint32_t)v1, /*float*/ rdx->field_10"),
        "{text}"
    );
    assert!(
        text.contains("(rcx, rdx->field_c, /*float*/ rdx->field_14"),
        "{text}"
    );
}

/// A number a compare reads as well, beside an integer register the
/// function received: the text says that either may be the argument.
#[test]
fn a_number_that_may_be_the_argument_is_named() {
    let store = fixtures::Scratch::new("float_results_rival");
    for function in ["tested_first", "tested_and_kept"] {
        let text = text(&store.0, function);
        assert!(
            text.contains("(rcx, /*?*/ rdx /* or xmm1=v1 */, /*float*/ rdx[5]"),
            "{text}"
        );
        assert!(text.contains("float v1 = rdx[4]"), "{text}");
    }
}

/// Numbers in two argument registers of which only one is meant: loaded for
/// a compare, or for the call on the other path. The object of the call and
/// the integer parameters stay, and none is added.
#[test]
fn a_number_left_beside_an_integer_argument_does_not_replace_it() {
    const COPIED: &str = "float_results/copied_numbers.dll";
    let store = fixtures::Scratch::new("float_results_beside");
    let text = |function: &str| exports::body(&exports::decompile(&store.0, COPIED, function, &[]));
    let one = "/*float*/ 1.0f /* 0x180002120 */";
    let shown = |function: &str, calls: &[&str]| {
        let text = text(function);
        for call in calls {
            assert!(text.contains(call), "{call}\n{text}");
        }
    };
    // `next->both(1.0f, b, 1)`, `next->pair(0, a)`
    let both = format!("->field_0)(v2, {one}, /*float*/ v1, 1)");
    shown("compared_then_passed", &[&both, "->field_10)(v2, 0"]);
    // `mixed(i, 1, 1.0f)`: XMM1 as the second argument cannot be ruled out.
    let mixed = format!("(rcx, /*?*/ rdx /* or xmm1=1.0f */, 1, {one})");
    shown("one_of_two_calls", &[&mixed]);
    // `one(t)`, `mixed(k, i, t)`: XMM3 is not an argument of `one`.
    shown(
        "other_of_two_calls",
        &[
            "->field_20)(rcx, /*float*/ v1",
            "->field_8)(rcx, v3, v2, /*float*/ v1)",
        ],
    );
    assert_eq!(
        text("other_of_two_calls").matches("/*float*/ v1").count(),
        2
    );
    shown("in_a_loop", &["->field_8)(v3, rdx, 1, /*float*/ v1)"]);
}

/// `same(t, t)`: XMM1 and XMM2 hold one number loaded for the call. Where a
/// compare read it too, RDX as the function received it may be meant.
#[test]
fn a_number_passed_twice_is_shown_twice() {
    const COPIED: &str = "float_results/copied_numbers.dll";
    let store = fixtures::Scratch::new("float_results_twice");
    let text = |function: &str| exports::body(&exports::decompile(&store.0, COPIED, function, &[]));
    let twice = "(rcx, /*float*/ v1, /*float*/ v1)";
    let three = "/*float*/ 3.0f /* 0x180002128 */";
    let passed = text("passed_twice");
    assert!(passed.contains(twice), "{passed}");
    assert!(
        passed.contains(&format!("(rcx, {three}, {three})")),
        "{passed}"
    );
    // `same(4.0f, 4.0f)`: RDX is a parameter the function has read.
    let four = "/*float*/ 4.0f /* 0x18000212c */";
    let tested = text("after_a_tested_register");
    assert!(
        tested.contains(&format!("(rcx, {four}, {four})")),
        "{tested}"
    );
    let after = text("passed_then_compared");
    assert!(after.contains(twice), "{after}");
    let compared = text("compared_and_passed_twice");
    assert!(
        compared.contains("(rcx, /*?*/ rdx /* or xmm1=v1 */, /*float*/ v1)"),
        "{compared}"
    );
}

/// 16 bytes of read-only data are the numbers the source copies; a section
/// the program may write holds what it wrote last.
#[test]
fn a_copied_constant_shows_its_values() {
    let store = fixtures::Scratch::new("float_results_constants");
    let copied = text(&store.0, "copy_constants");
    for value in [
        "(uint128_t)_mm_setr_ps(0.0f, 0.0f, 1.0f, 0.0f) /* 0x",
        "(uint128_t)_mm_setr_ps(0.5f, -2.0f, 0.1f, 3.0f) /* 0x",
        "(uint128_t)_mm_setr_pd(0.1, 4.0) /* 0x",
        "(uint128_t)_mm_setr_epi32(1, 2, 3, 4) /* 0x",
    ] {
        assert!(copied.contains(value), "{value}\n{copied}");
    }
    assert!(!copied.contains("&g_"), "{copied}");
    let writable = text(&store.0, "copy_writable");
    assert!(writable.contains("= *(uint128_t*)&g_"), "{writable}");
    assert!(!writable.contains("_mm_set"), "{writable}");
}

/// The import table binds `atof`, which is declared to return a `double`:
/// the call gives it, and that is no guess.
#[test]
fn a_declared_number_is_the_value_of_the_call() {
    let store = fixtures::Scratch::new("float_results_declared");
    let twice = text(&store.0, "parsed_twice");
    assert!(twice.contains("double v1 = atof("), "{twice}");
    assert!(!twice.contains("__result_xmm0"), "{twice}");
    assert!(!twice.contains("/*~*/"), "{twice}");
}

/// Calls through a table. The callee's prototype decides between R8 and XMM2
/// and is not in the image: a number the function wrote is named beside the
/// integer register it did not write.
#[test]
fn a_number_below_an_integer_argument_is_named_beside_a_leftover() {
    const TABLE: &str = "float_results/table_calls.dll";
    let store = fixtures::Scratch::new("float_results_table");
    let shown = |function: &str, call: &str| {
        let text = exports::body(&exports::decompile(&store.0, TABLE, function, &[]));
        assert!(text.contains(call), "{call}\n{text}");
    };
    // `f = o->weight * 2; o->weight = f; mixed(o, i, f, 2)`
    shown("stored_number", ", /*?*/ r8 /* or xmm2=v2 */, 2)");
    // `integers(o, i, i + 1, 2)`: R8 was written for the call.
    shown("stored_beside", "(rcx, rdx, (uint32_t)(rdx + 1), 2)");
}

/// `f` came in XMM2 and is passed on as it came. MSVC loads the table into
/// R8 and calls through it there: R8 or XMM2 may pass the third argument, and
/// the function reads `f` itself. Both are named, and neither replaces the
/// other.
#[test]
fn a_received_number_is_named_beside_the_table() {
    const TABLE: &str = "float_results/table_calls.dll";
    let store = fixtures::Scratch::new("float_results_handed_table");
    let text = |function: &str| exports::body(&exports::decompile(&store.0, TABLE, function, &[]));
    for function in ["stored_received", "widened"] {
        let text = text(function);
        assert!(
            text.contains("(rcx, rdx, /*?*/ v1 /* or xmm2 */, 2, "),
            "{text}"
        );
        assert!(!text.contains("takes the floating-point"), "{text}");
    }
    // Nothing here says that XMM2 holds a number: the table stays, and the
    // text says what it may be instead.
    let shown = text("table_in_r8");
    assert!(shown.contains("(rcx, rdx, v1, 2, "), "{shown}");
    assert_eq!(
        shown
            .matches("instead of the address of the call's table shown (at 0x")
            .count(),
        1,
        "{shown}"
    );
    // R8 was written for the call, or XMM2 by the function itself.
    for function in ["stored_beside", "stored_number"] {
        let shown = text(function);
        assert!(!shown.contains("of the call's table"), "{shown}");
    }
}

/// `with_table(o, o->table, 7)`: `mov rdx, rax` and `call [rax + 0xc8]` say
/// that the table is an argument, whatever the function received in XMM1.
#[test]
fn a_table_copied_for_the_call_is_passed() {
    let store = fixtures::Scratch::new("float_results_passed_table");
    for function in ["passes_table", "passes_vtable"] {
        for view in [&[][..], &["--readable"]] {
            let answer =
                exports::decompile(&store.0, "float_results/table_calls.dll", function, view);
            let text = exports::body(&answer);
            assert!(text.contains(", v1, 7)"), "{text}");
            assert!(!text.contains("/*?*/ v1"), "{text}");
            assert!(!text.contains("xmm1 */"), "{text}");
            assert!(!text.contains("of the call's table"), "{text}");
        }
    }
}

/// `scaled(o, f, g, k)`: EDX still holds `k * 3`, which the function
/// computed for itself, and XMM1 holds `f`, which it compares.
#[test]
fn a_received_number_is_named_beside_a_leftover() {
    let store = fixtures::Scratch::new("float_results_leftover");
    let output = exports::decompile(
        &store.0,
        "float_results/table_calls.dll",
        "computed_before",
        &[],
    );
    let text = exports::body(&output);
    assert!(text.contains("(rcx, /*?*/ v1 /* or xmm1 */, "), "{text}");
}

/// The `int` a table is indexed with is sign-extended in the code: the labels
/// are 0 to 12, which its 32 bits are too.
#[test]
fn a_switch_reads_the_int_itself() {
    let store = fixtures::Scratch::new("float_results_switch");
    let answer = exports::decompile(&store.0, IMAGE, "make_shape", &["--readable"]);
    let text = exports::body(&answer);
    assert!(text.contains("    switch (v1) {"), "{text}");
    assert!(text.contains("int32_t v1 = rdx->field_8;"), "{text}");
}

const JOINED: &str = "float_results/joined_results.dll";

/// `test [rcx], ax` moved its mask into RAX: that is no result, so each path
/// returns the number it computed.
#[test]
fn a_mask_a_test_read_is_no_result() {
    let store = fixtures::Scratch::new("float_results_mask");
    let text = exports::body(&exports::decompile(&store.0, JOINED, "weight_of", &[]));
    assert!(text.contains("float weight_of("), "{text}");
    assert!(!text.contains("is not rendered"), "{text}");
    assert!(!text.contains("return /*?*/ 0x100;"), "{text}");
    for value in ["return /*?*/ 0.0f;", "xmm1 + 1.0f", "v1 * xmm1;"] {
        assert!(text.contains(value), "{value}\n{text}");
    }
    // The function that returns the mask, beside a volatile read.
    let text = exports::body(&exports::decompile(&store.0, JOINED, "mask_of", &[]));
    assert!(text.contains("return /*?*/ 0x100;"), "{text}");
    assert!(!text.contains("float mask_of("), "{text}");
    // The counter, which the loop reads, is what this one returns.
    let text = exports::body(&exports::decompile(&store.0, JOINED, "place_of", &[]));
    assert!(text.contains("uint64_t place_of("), "{text}");
    assert!(!text.contains("return /*?*/ *r8;"), "{text}");
}

/// The number is what the one call returned, or the other.
#[test]
fn the_results_of_two_calls_are_joined() {
    let store = fixtures::Scratch::new("float_results_two_calls");
    let text = exports::body(&exports::decompile(&store.0, JOINED, "add_corrected", &[]));
    assert!(!text.contains("unknown_xmm0"), "{text}");
    assert!(text.contains("float v2 = sub_180001000(v1)"), "{text}");
    assert!(
        text.contains(" == 5) v2 = sub_180001020(rcx, v1)"),
        "{text}"
    );
    assert!(text.contains(" == 7) v2 = v2 - rcx->field_8;"), "{text}");
}

/// The two calls wrote XMM0 too, which only a `xorps` that clears it reads:
/// the integers they return stay the result.
#[test]
fn a_cleared_register_does_not_read_the_results_of_calls() {
    let store = fixtures::Scratch::new("float_results_cleared");
    let text = exports::body(&exports::decompile(&store.0, JOINED, "settled", &[]));
    assert!(text.contains("uint64_t v1 = sub_"), "{text}");
    assert!(text.contains("& 1) != 0) v1 = sub_"), "{text}");
    assert!(text.contains("return /*?*/ v1;"), "{text}");
}

/// The calls write XMM0, which only the return leaves in place, beside a
/// number loaded for a comparison: the integers they return are the result.
#[test]
fn what_calls_leave_in_xmm0_for_a_return_takes_no_integer_result() {
    let store = fixtures::Scratch::new("float_results_int");
    let image = "float_results/int_results.dll";
    let text = exports::body(&exports::decompile(&store.0, image, "tallied", &[]));
    assert!(text.contains("uint64_t tallied("), "{text}");
    // `return settle_keys(n, m);`, `return taken(k);` and `r`.
    assert_eq!(text.matches("return sub_").count(), 2, "{text}");
    assert!(text.contains(" = 0;"), "{text}");
    assert!(!text.contains("return;"), "{text}");
}

const KEPT: &str = "float_results/kept_results.dll";

/// `count` stays in EAX over whichever of two calls runs, both of functions
/// that write XMM0 alone. The comparison with 4 read it, so the code does not
/// say that it is the result; the text shows it and names both registers.
#[test]
fn a_number_kept_in_rax_over_either_of_two_calls_is_returned() {
    let store = fixtures::Scratch::new("float_results_kept_two");
    let text = exports::body(&exports::decompile(&store.0, KEPT, "open_valves", &[]));
    assert!(text.contains("uint32_t v1 = rcx->field_c;"), "{text}");
    assert!(text.contains("return /*?*/ v1;"), "{text}");
    assert!(text.contains("unknown (RAX, or XMM0 from"), "{text}");
}

/// `refill` returns nothing and leaves EAX alone: the result of `chosen` is
/// still there after it.
#[test]
fn a_call_that_leaves_rax_alone_gives_no_value() {
    let store = fixtures::Scratch::new("float_results_kept_void");
    let text = exports::body(&exports::decompile(
        &store.0,
        KEPT,
        "choose_and_refill",
        &[],
    ));
    assert!(text.contains("uint64_t v1 = sub_"), "{text}");
    assert!(text.contains(") sub_"), "{text}");
    assert_eq!(text.matches("v1 = ").count(), 1, "{text}");
    assert!(text.contains("return /*?*/ v1;"), "{text}");
}

/// A function whose header starts with the note of its register names its home
/// space as any other does.
#[test]
fn a_function_returning_xmm0_names_its_home_space() {
    let store = fixtures::Scratch::new("float_results_kept_home");
    let text = exports::body(&exports::decompile(
        &store.0,
        KEPT,
        "marked",
        &["--readable"],
    ));
    assert!(text.contains("/*xmm0*/ uint128_t marked("), "{text}");
    assert!(text.contains("float home_8[2];"), "{text}");
    assert!(!text.contains("*)(rsp"), "{text}");
}

/// C converts no `__m128i` to a number: the low lane is taken first.
#[test]
fn the_conversion_two_paths_share_takes_the_low_lane() {
    let store = fixtures::Scratch::new("float_results_kept_lane");
    let text = exports::body(&exports::decompile(&store.0, KEPT, "measured", &[]));
    assert!(text.contains("__m128i v2;"), "{text}");
    assert!(text.contains("(double)_mm_cvtsi128_si32(v2)"), "{text}");
}

/// The function reads what both calls left in XMM0, so they return there and
/// what they left in RAX is not the result: the text shows RAX and says so.
#[test]
fn what_calls_of_scalars_leave_in_rax_is_no_sure_result() {
    let store = fixtures::Scratch::new("float_results_kept_pair");
    let image = "float_results/kept_results.so";
    let text = exports::body(&exports::decompile(&store.0, image, "pour_either", &[]));
    assert!(text.contains("return type: unknown (RAX "), "{text}");
    assert!(text.contains(", or XMM0 from sub_"), "{text}");
    assert!(!text.contains("or void"), "{text}");
}

/// XMM0 holds at the return what a volatile read left there, or the call whose
/// integer is the result: the text shows one register and names both.
#[test]
fn a_number_beside_the_result_of_a_call_hides_no_rax() {
    for image in [KEPT, "float_results/kept_results.so"] {
        let store = fixtures::Scratch::new("float_results_kept_beside");
        let text = exports::body(&exports::decompile(&store.0, image, "read_beside", &[]));
        assert!(
            text.contains("unknown (XMM0 may hold a double result, or RAX that of a call)"),
            "{text}"
        );
    }
}

/// What the calls left in XMM0 is read, which says nothing about the function:
/// the text shows XMM0 and is partial for the integer it leaves out.
#[test]
fn a_joined_number_is_no_sure_result_beside_an_integer() {
    let store = fixtures::Scratch::new("float_results_kept_settled");
    let image = "float_results/kept_results.so";
    let text = exports::body(&exports::decompile(&store.0, image, "settled", &[]));
    assert!(text.contains("/*xmm0*/ uint128_t settled("), "{text}");
    assert!(
        text.contains("// partial: RAX may hold the result"),
        "{text}"
    );
}

const HELD: &str = "float_results/held_results.dll";

/// `count` stays in EAX over the joined calls and the last one, an argument
/// of one of them: the text returns it, not what a call left in RAX.
#[test]
fn a_count_held_over_joined_calls_is_returned() {
    let store = fixtures::Scratch::new("float_results_held");
    for flags in [&[][..], &["--readable"]] {
        let text = exports::body(&exports::decompile(&store.0, HELD, "count_valves", flags));
        assert!(text.contains("uint64_t v1 = rcx->field_c;"), "{text}");
        assert!(text.contains("return /*?*/ v1;"), "{text}");
        assert!(!text.contains("void /*~*/"), "{text}");
        assert!(!text.contains("left over from other work"), "{text}");
        assert!(!text.contains("// partial"), "{text}");
    }
    let text = exports::body(&exports::decompile(&store.0, HELD, "count_unless", &[]));
    assert!(text.contains("return v1;"), "{text}");
}

/// The function ends in a jump to one that returns nothing and leaves RAX
/// alone, with `count` in it. The text shows no result and says that one may
/// be missing.
#[test]
fn a_jump_with_the_result_in_rax_leaves_the_text_partial() {
    let store = fixtures::Scratch::new("float_results_held_jump");
    let text = exports::body(&exports::decompile(&store.0, HELD, "count_twice", &[]));
    assert!(text.contains("/*?*/ void count_twice("), "{text}");
    assert!(
        text.contains("// partial: RAX or XMM0 may hold a result, and the text shows none"),
        "{text}"
    );
}

/// The debug information says that the function returns nothing. What
/// `marked` leaves in RAX, or the calls in XMM0, is no result.
#[test]
fn a_stated_void_wins_over_what_calls_leave() {
    let store = fixtures::Scratch::new("float_results_held_void");
    let image = "float_results/held_results.so";
    let path = exports::fixture(image);
    let loaded = std::process::Command::new(env!("CARGO_BIN_EXE_zword"))
        .arg("types-load")
        .args([&path, &path])
        .arg("--store")
        .arg(&store.0)
        .output()
        .expect("running zword");
    assert!(loaded.status.success());
    for name in ["settle", "settle_marks"] {
        for flags in [&[][..], &["--readable"]] {
            let text = exports::body(&exports::decompile(&store.0, image, name, flags));
            assert!(
                text.contains(&format!("\nvoid {name}(struct Tank *t")),
                "{text}"
            );
            assert!(!text.contains("return v"), "{text}");
            assert!(!text.contains("return /*?*/"), "{text}");
        }
    }
    let text = exports::body(&exports::decompile(&store.0, image, "count_twice", &[]));
    assert!(text.contains("\nint count_twice(struct Tank *t"), "{text}");
    assert!(text.contains("return v1;"), "{text}");
}

const ONE: &str = "float_results/one_call.dll";

/// `count` stays in EAX over one call of a function that returns a float,
/// and over what follows it: the text returns what `counted` gave.
#[test]
fn a_count_held_over_one_call_is_returned() {
    let store = fixtures::Scratch::new("float_results_one");
    for name in ["count_once", "count_noted", "count_either"] {
        for flags in [&[][..], &["--readable"]] {
            let text = exports::body(&exports::decompile(&store.0, ONE, name, flags));
            assert!(text.contains(&format!("uint64_t {name}(")), "{text}");
            assert!(
                text.contains("uint64_t v2 = sub_180001000(rcx, v1)"),
                "{text}"
            );
            assert!(text.contains("return /*?*/ v2;"), "{text}");
            assert!(!text.contains("// partial"), "{text}");
        }
    }
}

/// What a function that returns a float computed it from in RAX is not taken
/// for the result of one that returns nothing.
#[test]
fn what_a_number_was_made_from_is_no_result() {
    let store = fixtures::Scratch::new("float_results_one_void");
    let text = exports::body(&exports::decompile(&store.0, ONE, "drain", &[]));
    assert!(text.contains("/*?*/ void drain("), "{text}");
    assert!(!text.contains("return /*"), "{text}");
}

/// The callee is a copy GCC makes (`scaled.isra.0`), to which the debug
/// information gives no type. The text takes its float, which it leaves in
/// XMM0, and nothing from RAX: nothing is missing.
#[test]
fn a_float_of_a_copied_function_leaves_the_text_complete() {
    let store = fixtures::Scratch::new("float_results_copied");
    let image = "float_results/copied_callee.so";
    let path = exports::fixture(image);
    let loaded = std::process::Command::new(env!("CARGO_BIN_EXE_zword"))
        .arg("types-load")
        .args([&path, &path])
        .arg("--store")
        .arg(&store.0)
        .output()
        .expect("running zword");
    assert!(loaded.status.success());
    for name in ["fill", "take", "both"] {
        for flags in [&[][..], &["--readable"]] {
            let text = exports::body(&exports::decompile(&store.0, image, name, flags));
            assert!(
                text.contains(&format!("\nvoid {name}(struct Tank *t")),
                "{text}"
            );
            assert!(text.contains(" = scaled_isra_0("), "{text}");
            assert!(!text.contains("// partial"), "{text}");
        }
    }
}

/// `negated` returns an `__m128` by its prototype, of which the caller takes
/// the low lane: the call alone is no `float`. `doubled` returns one.
#[test]
fn a_call_that_returns_a_vector_is_no_float() {
    const VECTORS: &str = "float_results/vector_results.so";
    let store = fixtures::Scratch::new("float_results_vector");
    let image = exports::fixture(VECTORS);
    let loaded = std::process::Command::new(env!("CARGO_BIN_EXE_zword"))
        .arg("types-load")
        .arg(&image)
        .arg("--store")
        .arg(&store.0)
        .output()
        .unwrap();
    assert!(loaded.status.success());
    let text = |function: &str| {
        exports::body(&exports::decompile(
            &store.0,
            VECTORS,
            function,
            &["--readable"],
        ))
    };
    let vector = text("lane_of_vector");
    assert!(vector.contains("    negated(s);\n"), "{vector}");
    assert!(!vector.contains("= negated(s)"), "{vector}");
    assert!(
        vector.contains(" = _mm_cvtss_f32((__m128)__result_xmm0());"),
        "{vector}"
    );
    let number = text("number");
    assert!(number.contains("= doubled(s);"), "{number}");
}

const RUNNING: [&str; 2] = [
    "float_results/running_results.dll",
    "float_results/running_results.so",
];

/// A running value only its own loop reads, a number stored as well as
/// returned on another path, and one made from stored numbers: each is the
/// result. Under Microsoft x64 the counter left in RAX is none beside it.
/// Under System V that counter may be the second part of a structure; only
/// `edge_sum` computes a last value there that nothing else reads.
#[test]
fn a_running_value_is_the_result() {
    let store = fixtures::Scratch::new("float_results_running");
    let body = |image, function| exports::body(&exports::decompile(&store.0, image, function, &[]));
    for (image, function, kind) in [
        (RUNNING[0], "edge_sum", "float"),
        (RUNNING[0], "spring_step", "float"),
        (RUNNING[0], "root_between", "double"),
        (RUNNING[0], "capped_sum", "float"),
        (RUNNING[1], "edge_sum", "float"),
    ] {
        let text = body(image, function);
        assert!(
            text.contains(&format!("\n{kind} {function}(")),
            "{image}\n{text}"
        );
        assert!(!text.contains("// partial"), "{image}\n{text}");
        assert!(!text.contains("return;"), "{image}\n{text}");
    }
    let peak = body(RUNNING[0], "peak");
    assert!(peak.contains("float peak("), "{peak}");
    assert!(!peak.contains("// partial"), "{peak}");
    for function in ["spring_step", "root_between", "capped_sum", "peak"] {
        let text = body(RUNNING[1], function);
        assert!(text.contains("// return type: unknown"), "{text}");
    }
}

/// `struct { double first, second; }` whose second half is the argument that
/// lies in XMM1 already: the sum is shown and marked, whether the function
/// reads that argument or not and whether a caller here reads both halves.
#[test]
fn an_argument_left_in_xmm1_may_be_half_of_the_result() {
    let store = fixtures::Scratch::new("float_results_second");
    for function in ["carried", "handed", "sheared"] {
        let text = exports::body(&exports::decompile(&store.0, RUNNING[1], function, &[]));
        assert!(
            text.contains(&format!("\n/*?*/ double {function}(")),
            "{text}"
        );
        assert!(text.contains("// return type: unknown"), "{text}");
        assert!(!text.contains("// partial"), "{text}");
    }
}

/// The entry of a list that lies nearest is the result, not the distance the
/// loop leaves in XMM0.
#[test]
fn a_least_distance_left_in_xmm0_is_not_the_result() {
    let store = fixtures::Scratch::new("float_results_nearest");
    let text = exports::body(&exports::decompile(&store.0, RUNNING[1], "nearest", &[]));
    assert!(!text.contains("// return type: unknown"), "{text}");
    assert!(!text.contains("return /*?*/"), "{text}");
}

/// `emitted` takes one number. The code holds it in XMM1 and copies it to
/// XMM0 for the call: one number is listed, or the text says it is not shown.
#[test]
fn the_source_of_a_copied_argument_is_no_second_one() {
    let store = fixtures::Scratch::new("float_results_copied");
    let text = exports::body(&exports::decompile(&store.0, RUNNING[1], "announced", &[]));
    let call = (text.lines().find(|line| line.contains(" emitted("))).expect("the call");
    let numbers = call.matches("/*float*/").count();
    assert!(
        numbers == 1 || numbers == 0 && text.contains("argument is not rendered"),
        "{text}"
    );
}

/// `return 3.0f;` of a function nothing but one caller reaches: the load is
/// the result, a `float` as the caller reads it, though XMM1 is untouched.
#[test]
fn a_constant_a_caller_reads_is_a_float() {
    let store = fixtures::Scratch::new("float_results_constant");
    let raised = exports::body(&exports::decompile(&store.0, RUNNING[1], "raised", &[]));
    let callee = raised.split("sub_").nth(1).expect("the call");
    let address = format!("0x{}", callee.split('(').next().unwrap());
    for flags in [&[][..], &["--readable"]] {
        let text = exports::body(&exports::decompile(&store.0, RUNNING[1], &address, flags));
        assert!(text.contains("\nfloat sub_"), "{text}");
        assert!(text.contains("return 3.0f"), "{text}");
    }
}

/// The sum beside the count of `struct { double; long long; }` is half of the
/// result, the count left by a loop or copied from a parameter that other code
/// reads; three floats fill XMM0 and XMM1, also behind the check of the stack
/// protector: none is one sure number.
#[test]
fn half_of_a_structure_is_no_sure_result() {
    let store = fixtures::Scratch::new("float_results_half");
    let image = RUNNING[1];
    for function in ["mean_of", "middle", "mean", "checked"] {
        let text = exports::body(&exports::decompile(&store.0, image, function, &[]));
        assert!(text.contains("// return type: unknown"), "{text}");
        assert!(!text.contains(&format!("\nfloat {function}(")), "{text}");
        assert!(!text.contains(&format!("\ndouble {function}(")), "{text}");
    }
}

/// `smaller(larger(q, 0), 1)`: what the first call returned stays in XMM0,
/// below the 1 written to XMM1 for the second.
#[test]
fn a_result_handed_to_the_next_call_is_an_argument() {
    let store = fixtures::Scratch::new("float_results_nested");
    for image in RUNNING {
        let text = exports::body(&exports::decompile(&store.0, image, "clamped", &[]));
        assert!(text.contains("\nfloat clamped("), "{image}\n{text}");
        assert!(!text.contains("__result_xmm0()"), "{image}\n{text}");
        assert!(
            text.contains("/*float*/ v1, /*float*/ 1.0f"),
            "{image}\n{text}"
        );
    }
}

/// cl keeps the computation of `x` and `y`, which nothing uses after the
/// loops: the number it leaves in XMM0 is no sure result beside the int the
/// call left in RAX.
#[test]
fn a_loop_nothing_uses_the_numbers_of_returns_none() {
    let store = fixtures::Scratch::new("float_results_turned");
    let text = exports::body(&exports::decompile(&store.0, RUNNING[0], "turned", &[]));
    assert!(!text.contains("float turned("), "{text}");
    let call = text.find("uint64_t v7 = sub_").expect("the call");
    assert_eq!(
        text[call..].matches("return /*?*/ v7;").count(),
        2,
        "{text}"
    );
}

/// `tanf(acosf(x))`: the declarations of both say that they take the number,
/// and nothing writes XMM0 between the calls.
#[test]
fn a_result_handed_to_a_library_function_is_its_argument() {
    let store = fixtures::Scratch::new("float_results_slope");
    let text = exports::body(&exports::decompile(&store.0, RUNNING[1], "slope", &[]));
    assert!(text.contains("acosf(/*float*/ xmm0);"), "{text}");
    assert!(text.contains(" = tanf(/*float*/ v1);"), "{text}");
}

const STRAY: &str = "float_results/stray_numbers.so";

/// `on->steep(3)`, `rolled(0, n)` and `emitted(from, id, loud, 75)`: the number
/// that lies in XMM0 for a path that returns it, and the one in XMM1 that is
/// the source of the copy or the `double` compared, are no sure arguments.
#[test]
fn a_number_made_for_something_else_is_no_sure_argument() {
    let store = fixtures::Scratch::new("float_results_stray");
    let call = |function, callee: &str| {
        let text = exports::body(&exports::decompile(
            &store.0,
            STRAY,
            function,
            &["--readable"],
        ));
        let line = text.lines().rfind(|line| line.contains(callee));
        line.unwrap_or_else(|| panic!("the call\n{text}"))
            .to_owned()
    };
    for (function, callee, number) in [
        ("step_down", "(**(uint64_t*)(*", "/*float*/ 1.0f"),
        ("drawn", "rolled(", "/*xmm0*/ 0"),
    ] {
        let line = call(function, callee);
        assert!(line.contains(&format!("/*?*/ {number}")), "{line}");
    }
    for function in ["announced", "reported"] {
        let line = call(function, "emitted(");
        let sure = line.matches(", /*float*/").count() + line.matches(", /*double*/").count();
        assert!(sure <= 1, "{line}");
    }
    for (function, number) in [
        ("told", "(?, /*float*/ 1.0f"),
        ("told_first", "(?, /*float*/ "),
    ] {
        let line = call(function, "(**(uint64_t*)(*");
        assert!(line.contains(number), "{line}");
    }
}

/// The counter left in RAX and the products left in XMM1 are needed by the
/// loop, the sum in XMM0 by nothing: the sum is shown, marked, as it may be the
/// first part of a structure.
#[test]
fn a_sum_beside_a_counter_is_shown() {
    let store = fixtures::Scratch::new("float_results_counter");
    let text = exports::body(&exports::decompile(&store.0, STRAY, "product", &[]));
    assert!(text.contains("\n/*?*/ float product("), "{text}");
    let note = "// return type: unknown (XMM0 may hold a double result, RAX or XMM1 a second one)";
    assert!(text.contains(note), "{text}");
    assert!(!text.contains("// partial"), "{text}");
}

/// Structures of two parts built at -O1, -O2 and -O3 (second_results.cpp). A
/// second part made for the return alone is a result: shown with the first, or
/// the text is partial. One that is a counter, a divisor or a factor too cannot
/// be told from what is left over: the number is shown, marked, and the note
/// names the register of the other. `weighed` returns the sum on every path
/// at -O1 and -O2, declared without a mark (`emit::certain_alone`).
#[test]
fn the_second_part_of_a_structure_is_not_passed_over() {
    for level in 1..=3 {
        let store = fixtures::Scratch::new(&format!("float_results_second_{level}"));
        let image = format!("float_results/second_results_o{level}.so");
        let show = |function| exports::body(&exports::decompile(&store.0, &image, function, &[]));
        let partial = "// partial: floating-point return value is not rendered";
        let text = show("sum_and_next");
        assert!(text.contains(partial), "-O{level} {text}");
        let text = show("sum_and_scaled");
        assert!(
            text.contains(partial)
                || text.starts_with("zw_xmm0_xmm1")
                || text.contains("\nzw_xmm0_xmm1 "),
            "-O{level} {text}"
        );
        for (function, register, from) in [
            ("mean", "RAX", 1),
            ("weighed", "XMM1", 3),
            ("halved", "XMM1", 1),
        ] {
            if level < from {
                continue;
            }
            let text = show(function);
            // Both numbers, stored side by side for the return.
            if function == "halved" && text.contains("\nzw_xmm0_xmm1 halved(") {
                continue;
            }
            let header = format!("\n/*?*/ double {function}(");
            assert!(text.contains(&header), "-O{level} {text}");
            assert!(!text.contains("// partial"), "-O{level} {text}");
            let note = text
                .lines()
                .find(|line| line.starts_with("// return type: unknown ("));
            assert!(
                note.is_some_and(|note| note.contains(register)),
                "-O{level} {text}"
            );
        }
        assert!(show("total").contains("double total("), "-O{level}");
        // At -O1 and -O2 the running sum looks like the whole result.
        if level < 3 {
            let text = show("weighed");
            assert!(text.contains("\ndouble weighed("), "-O{level} {text}");
            let note = "the result is XMM0 alone: XMM1 may hold a second one";
            assert!(text.contains(note), "-O{level} {text}");
        }
    }
}

/// The builds of `stated_results.cpp`, each with the file that holds its types.
const STATED: [(&str, &str); 2] = [
    (
        "float_results/stated_results.dll",
        "float_results/stated_results.pdb",
    ),
    (
        "float_results/stated_results.so",
        "float_results/stated_results.so",
    ),
];

fn types(store: &std::path::Path, command: &str, image: &str, arguments: &[&str]) {
    let done = std::process::Command::new(env!("CARGO_BIN_EXE_zword"))
        .arg(command)
        .arg(exports::fixture(image))
        .args(arguments)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
}

fn load_types(store: &std::path::Path, image: &str, debug: &str) {
    let debug = exports::fixture(debug);
    types(
        store,
        "types-load",
        image,
        &[debug.to_str().expect("a path")],
    );
}

/// The prototype says `float` or `double`: what XMM0 holds at each return is
/// the result, though the code stored, compared or loaded the number too.
#[test]
fn a_stated_number_is_the_result() {
    for (index, (image, debug)) in STATED.into_iter().enumerate() {
        let store = fixtures::Scratch::new(&format!("float_results_stated_{index}"));
        load_types(&store.0, image, debug);
        for flags in [&[][..], &["--readable"]] {
            let show = |name| exports::body(&exports::decompile(&store.0, image, name, flags));
            for (name, ty) in [
                ("filter_step", "float"),
                ("wrap_turn", "float"),
                ("gun_damage", "float"),
                ("keep_scaled", "double"),
                ("clamp_gun", "float"),
                ("squared_edge", "float"),
                ("same", "float"),
            ] {
                let text = show(name);
                let header = text
                    .lines()
                    .find(|line| line.contains(&format!("{name}(")))
                    .unwrap_or_else(|| panic!("{text}"));
                assert!(header.starts_with(&format!("{ty} ")), "{text}");
                assert!(!text.contains("return /*?*/"), "{text}");
                assert!(!text.contains("return;"), "{text}");
                assert!(!text.contains("// partial"), "{text}");
                assert!(!text.contains("// return type"), "{text}");
            }
            assert!(show("gun_damage").contains("return gun->damage;"));
            assert!(show("clamp_gun").contains("return -1.0f"));
            assert!(show("same").contains("return x;"));
            // The sum that is stored and then taken into the next two.
            let step = show("filter_step");
            assert!(step.contains("float v1 = "), "{step}");
            assert!(step.contains("return v1;"), "{step}");
            // The callee's number, not a register.
            let edge = show("squared_edge");
            assert!(edge.contains(" dot("), "{edge}");
            assert!(!edge.contains("__result_xmm0"), "{edge}");
            // Declared `int`: the sum in XMM0 is no result.
            let stored = show("store_sum");
            assert!(stored.contains("int "), "{stored}");
            assert!(stored.contains(" > 2.0f"), "{stored}");
            assert!(!stored.contains("return v1;"), "{stored}");
        }
    }
}

/// Without a prototype the code alone does not tell, before the types are
/// loaded and after they are removed.
#[test]
fn a_result_is_stated_only_while_the_prototype_is() {
    for (index, (image, debug)) in STATED.into_iter().enumerate() {
        let store = fixtures::Scratch::new(&format!("float_results_unstated_{index}"));
        let show = || exports::body(&exports::decompile(&store.0, image, "gun_damage", &[]));
        let before = show();
        assert!(before.contains("return /*?*/ "), "{before}");
        load_types(&store.0, image, debug);
        let stated = show();
        assert!(stated.contains("return gun->damage;"), "{stated}");
        types(&store.0, "types-remove", image, &["--all-debug-info"]);
        assert_eq!(show(), before);
    }
}

/// `dot` returns a number in XMM0 and never writes RAX: the caller, whose last
/// call it is, returns the type of `dot`, whatever it is.
#[test]
fn the_number_of_the_last_call_is_no_integer() {
    let store = fixtures::Scratch::new("float_results_last_number");
    let (image, _) = STATED[0];
    let text = exports::body(&exports::decompile(&store.0, image, "squared_edge", &[]));
    assert!(text.contains("\n/*?*/ auto squared_edge("), "{text}");
    assert!(text.contains("return /*?*/ sub_180001000("), "{text}");
}

/// GCC's copy of a function (`total.isra.0`) may return nothing: the
/// prototype the debug information gives it is the source function's. An
/// instance GCC left as it is returns what it states.
#[test]
fn a_changed_copy_of_a_function_states_no_result() {
    const IMAGE: &str = "float_results/cloned_results.so";
    const STRIPPED: &str = "float_results/cloned_results_stripped.so";
    let store = fixtures::Scratch::new("float_results_cloned");
    load_types(&store.0, IMAGE, IMAGE);
    // Without a symbol only DWARF's entry says that it is an instance.
    let stripped = fixtures::Scratch::new("float_results_cloned_stripped");
    load_types(&stripped.0, STRIPPED, IMAGE);
    let named = ["_ZL5totalP4Partf.isra.0", "_ZL4keepP4Partf.isra.0"];
    for ((store, image, copies), flags) in [
        (&store, IMAGE, named),
        (&stripped, STRIPPED, ["0x1130", "0x1100"]),
    ]
    .into_iter()
    .flat_map(|image| [(image, &[][..]), (image, &["--readable"])])
    {
        let decompile = |function| exports::decompile(&store.0, image, function, flags);
        for copy in copies {
            let answer = decompile(copy);
            let text = exports::body(&answer);
            assert!(text.contains("isra_0(") || image == STRIPPED, "{text}");
            for returned in text.split("return ").skip(1) {
                if returned.starts_with("type: ") {
                    continue;
                }
                assert!(returned.starts_with("/*?*/"), "{text}");
            }
            assert_ne!(answer["return_type"]["status"], "proven", "{text}");
        }
        let text = exports::body(&decompile("reach"));
        assert!(text.contains("float reach("), "{text}");
        assert!(
            text.contains("return ") && !text.contains("/*?*/"),
            "{text}"
        );
    }
}

/// What a call left in XMM0 is no result where the callee returns nothing or
/// an integer: the C++ has no return on that way.
#[test]
fn what_a_callee_without_a_number_leaves_is_marked() {
    for (build, flags) in ["void_callees", "void_callees_od"]
        .into_iter()
        .flat_map(|build| [(build, &[][..]), (build, &["--readable"])])
    {
        let image = format!("float_results/{build}.dll");
        let store = fixtures::Scratch::new(&format!("float_results_{build}_{}", flags.len()));
        load_types(&store.0, &image, &format!("float_results/{build}.pdb"));
        let show = |name| exports::body(&exports::decompile(&store.0, &image, name, flags));
        for name in ["ends_in_void", "ends_in_int", "ends_in_own"] {
            let text = show(name);
            assert_eq!(text.matches("return /*?*/ ").count(), 1, "{text}");
            assert_eq!(text.matches("return ").count(), 2, "{text}");
            let other = text.split("return ").skip(1);
            let other = other.filter(|value| !value.starts_with("/*?*/"));
            assert_eq!(other.count(), 1, "{text}");
        }
        for name in ["ends_in_float", "goes_on"] {
            let text = show(name);
            assert!(!text.contains("return /*?*/"), "{text}");
        }
    }
}

/// A sweep of a store that was swept under other declarations gives what one
/// of a new store gives.
#[test]
fn a_sweep_follows_a_changed_result() {
    const IMAGE: &str = "float_results/stated_results.dll";
    const DAMAGE: &str = "0x1800010a0";
    const SCALED: &str = "0x1800010b0";
    type Declared = [(&'static str, Option<&'static str>); 2];
    let steps: [Declared; 5] = [
        [(DAMAGE, None), (SCALED, None)],
        [(DAMAGE, Some("float gun_damage(void *p)")), (SCALED, None)],
        [
            (DAMAGE, Some("int gun_damage(void *p)")),
            (SCALED, Some("double keep_scaled(double *p, double x)")),
        ],
        [
            (DAMAGE, None),
            (SCALED, Some("float keep_scaled(double *p, double x)")),
        ],
        [(DAMAGE, Some("float gun_damage(void *p)")), (SCALED, None)],
    ];
    let sweep = |store: &std::path::Path| {
        let output = store.with_extension("tsv");
        let path = output.to_str().expect("a path");
        types(
            store,
            "sweep-export",
            IMAGE,
            &["--output", path, "--readable"],
        );
        let rows = std::fs::read_to_string(&output).expect("the export");
        std::fs::remove_file(&output).expect("removing the export");
        // The address, the status and the text: the rest names artifacts.
        (rows.lines())
            .map(|row| row.split('\t').take(3).collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
    };
    let declare = |store: &std::path::Path, address, signature| {
        let arguments = ["--address", address, "--signature", signature];
        types(store, "types-apply", IMAGE, &arguments);
    };
    let kept = fixtures::Scratch::new("float_results_swept");
    let mut before: Declared = steps[0];
    let mut earlier: Vec<Vec<String>> = Vec::new();
    for (index, step) in steps.into_iter().enumerate() {
        let new = fixtures::Scratch::new(&format!("float_results_swept_new_{index}"));
        for ((address, signature), (_, old)) in step.into_iter().zip(before) {
            match signature {
                Some(signature) => {
                    declare(&new.0, address, signature);
                    declare(&kept.0, address, signature);
                }
                None if old.is_some() => {
                    let arguments = ["--kind", "signature", "--address", address];
                    types(&kept.0, "types-remove", IMAGE, &arguments);
                }
                None => {}
            }
        }
        let rows = sweep(&kept.0);
        assert_eq!(rows, sweep(&new.0), "step {index}");
        assert_ne!(Some(&rows), earlier.last(), "step {index}");
        earlier.push(rows);
        before = step;
    }
}

/// Functions whose callers take one number out of a result in two registers,
/// or read no result at all, at -O0, -O1 and -O2 (`called_results.cpp`).
const CALLED: [&str; 3] = [
    "float_results/called_results_o0.so",
    "float_results/called_results_o1.so",
    "float_results/called_results_o2.so",
];

/// The declaration line of `function` in both views.
fn declared(store: &std::path::Path, image: &str, function: &str) -> [String; 2] {
    [&[][..], &["--readable"]].map(|flags| {
        let text = exports::body(&exports::decompile(store, image, function, flags));
        (text.lines())
            .find(|line| line.contains('(') && line.ends_with('{') && !line.starts_with("//"))
            .unwrap_or_else(|| panic!("{image} {function}\n{text}"))
            .to_owned()
    })
}

fn one_number(header: &str) -> bool {
    header.starts_with("double ") || header.starts_with("float ")
}

/// Three floats, two doubles, a float beside a double and a complex number
/// come back in XMM0 and XMM1, though each caller reads XMM0 alone.
#[test]
fn a_result_in_two_registers_is_no_number() {
    let store = fixtures::Scratch::new("float_results_called_two");
    for image in CALLED {
        for function in ["corner", "turned", "moved", "both", "mixed", "product"] {
            for header in declared(&store.0, image, function) {
                assert!(!one_number(&header), "{image} {header}");
            }
        }
        for function in ["corner", "both", "mixed", "product"] {
            for header in declared(&store.0, image, function) {
                assert!(header.starts_with("zw_xmm0_xmm1 "), "{image} {header}");
            }
        }
    }
}

/// `struct { float x, y; }` fills the low half of XMM0.
#[test]
fn two_floats_in_one_register_are_no_double() {
    let store = fixtures::Scratch::new("float_results_called_flat");
    for image in CALLED {
        for header in declared(&store.0, image, "flat") {
            assert!(header.starts_with("/*?*/ "), "{image} {header}");
        }
        // Loaded whole: at -O0 by way of RAX, like a `double`.
        if !image.ends_with("o0.so") {
            for header in declared(&store.0, image, "held") {
                assert!(header.starts_with("/*?*/ "), "{image} {header}");
            }
        }
    }
}

/// Callers that read 4 bytes of a result first, and all 8 after, make no
/// `float` of a `double`, in the evidence or in a header.
#[test]
fn a_double_the_callers_halve_is_no_float() {
    let store = fixtures::Scratch::new("float_results_called_low");
    for image in CALLED {
        for function in ["stored", "tailed", "pointed"] {
            for flags in [&[][..], &["--readable"]] {
                let text = exports::body(&exports::decompile(&store.0, image, function, flags));
                assert!(!text.contains("inferred float"), "{image} {text}");
            }
            for header in declared(&store.0, image, function) {
                assert!(!header.starts_with("float "), "{image} {header}");
                assert!(!header.starts_with("/*?*/ float "), "{image} {header}");
            }
        }
        for header in declared(&store.0, image, "stored") {
            assert!(header.starts_with("double "), "{image} {header}");
        }
    }
}

/// What returns a `double` is declared so without a mark; a function that
/// stores the number as well is not `void`, and a `float` is no `double`.
#[test]
fn a_number_the_callers_read_stays_one() {
    let store = fixtures::Scratch::new("float_results_called_one");
    for image in CALLED {
        for header in declared(&store.0, image, "weight") {
            assert!(header.starts_with("double "), "{image} {header}");
            assert!(!header.contains("/*~*/"), "{image} {header}");
        }
        for function in ["chosen", "noted"] {
            let [_, readable] = declared(&store.0, image, function);
            // At -O1 `chosen` returns a number the text does not show.
            let open = function == "chosen" && readable.starts_with("/*?*/ ");
            assert!(
                open || readable.starts_with("double "),
                "{image} {readable}"
            );
            for header in declared(&store.0, image, function) {
                assert!(!header.starts_with("float "), "{image} {header}");
                assert!(!header.starts_with("void "), "{image} {header}");
            }
        }
        // One return loads the `float`, the other hands on a call's: at -O2 the
        // text shows both.
        if image.ends_with("o2.so") {
            for header in declared(&store.0, image, "picked") {
                assert!(header.starts_with("float "), "{image} {header}");
            }
        }
        for function in ["scale", "part", "picked"] {
            for header in declared(&store.0, image, function) {
                assert!(!header.starts_with("double "), "{image} {header}");
                assert!(!header.starts_with("void "), "{image} {header}");
            }
            // Another function's call left the number: that the callers read
            // 4 bytes of it is no proof.
            let [_, readable] = declared(&store.0, image, function);
            let marked = readable.starts_with("/*?*/ ");
            assert!(
                marked || readable.starts_with("float "),
                "{image} {readable}"
            );
        }
    }
}

/// XMM0 holds what the last call left. The callers fill it with ones, call a
/// function that takes `...` with AL = 0, divide on the x87 stack, or keep a
/// number of their own there: none reads a result.
#[test]
fn a_number_left_by_a_call_no_caller_reads_is_no_result() {
    let store = fixtures::Scratch::new("float_results_called_none");
    for image in CALLED {
        for function in ["fill", "fill_ones", "fill_said", "fill_long", "mark"] {
            for header in declared(&store.0, image, function) {
                assert!(!one_number(&header), "{image} {header}");
            }
        }
        for function in ["fill", "fill_ones", "fill_said"] {
            let [_, readable] = declared(&store.0, image, function);
            assert!(readable.starts_with("void "), "{image} {readable}");
        }
    }
}

/// The low four bytes of a `double` are stored, on the cl /O1 and /O2 builds
/// of `tests/fixtures/low_half`. The callee, which returns on one path what
/// another function left, is no function that returns a `float`: `float v =
/// f(x)` would round. Callees of the same shape are read as what they return.
#[test]
fn the_low_half_of_a_double_is_not_its_value() {
    let store = fixtures::Scratch::new("float_results_low_half");
    for level in ["o1", "o2"] {
        let image = format!("low_half/low_half_{level}.dll");
        let text = |function: &str| {
            exports::body(&exports::decompile(
                &store.0,
                &image,
                function,
                &["--readable"],
            ))
        };
        let low = text("low_of_double");
        assert!(!low.contains("= sub_"), "{low}");
        assert!(low.contains("__result_xmm0()"), "{low}");
        let float = text("whole_float");
        assert!(float.contains("float *rcx"), "{float}");
        assert!(float.contains("rcx[0] = sub_"), "{float}");
        let double = text("whole_double");
        assert!(double.contains("double *rcx"), "{double}");
        assert!(double.contains("rcx[1] = sub_"), "{double}");
    }
}

/// The text of `function` by default and as `--readable` prints it.
fn both_texts(store: &std::path::Path, image: &str, function: &str) -> [String; 2] {
    [&[][..], &["--readable"]]
        .map(|flags| exports::body(&exports::decompile(store, image, function, flags)))
}

/// A parameter that is only stored by MOVSS or MOVSD, or only handed to a
/// function that reads it so, is that number; a constant and a result handed
/// to such a function are too.
#[test]
fn a_number_only_passed_on_has_the_type_of_its_use() {
    let store = fixtures::Scratch::new("float_results_passed");
    let image = "passed_numbers/numbers.dll";
    for (function, parameter) in [
        ("set_width", "float xmm1 /*~*/) {"),
        ("set_depth", "double xmm1) {"),
        ("hand_on", "float xmm1 /*~*/) {"),
        ("hand_on_twice", "float xmm1 /*~*/) {"),
        ("hand_on_depth", "double xmm1) {"),
        ("down", "float xmm2 /*~*/) {"),
    ] {
        for text in both_texts(&store.0, image, function) {
            assert!(text.contains(parameter), "{text}");
            assert!(!text.contains("(uint32_t)xmm"), "{text}");
            assert!(!text.contains("(uint64_t)xmm"), "{text}");
        }
    }
    for text in both_texts(&store.0, image, "zeros") {
        for call in ["/*float*/ 0.0f)", "/*double*/ 0.0)"] {
            assert!(text.contains(call), "{call}\n{text}");
        }
        assert!(!text.contains("/*xmm1*/"), "{text}");
    }
    for text in both_texts(&store.0, image, "result_handed_on") {
        assert!(!text.contains("uint128_t"), "{text}");
        assert!(!text.contains("__result_xmm0"), "{text}");
    }
    // The readable text guesses that a call through a pointer returns it.
    let [stated, readable] = both_texts(&store.0, image, "result_stored");
    for text in [&stated, &readable] {
        assert!(!text.contains("uint128_t"), "{text}");
    }
    assert!(stated.contains("__result_xmm0()"), "{stated}");
    assert!(!readable.contains("__result_xmm0()"), "{readable}");
    assert!(readable.contains(") /*~*/;"), "{readable}");
    // Only the function itself is ever handed the number.
    for text in both_texts(&store.0, image, "nothing_known") {
        assert!(!text.contains("float"), "{text}");
    }
}

/// MOVSS also stores the low half of a `double`: where a caller passes one, the
/// parameter is no `float`.
#[test]
fn the_low_half_of_a_double_is_no_float_parameter() {
    let store = fixtures::Scratch::new("float_results_low_half_passed");
    let image = "passed_numbers/numbers.dll";
    for text in both_texts(&store.0, image, "set_low_half") {
        assert!(text.contains("uint128_t xmm1) {"), "{text}");
        assert!(text.contains("= (uint32_t)xmm1;"), "{text}");
    }
    for function in ["hand_half_on", "hand_half_on_again"] {
        for text in both_texts(&store.0, image, function) {
            assert!(text.contains("double xmm1) {"), "{text}");
            assert!(!text.contains("/*float*/"), "{text}");
            assert!(!text.contains("_mm_cvtss_f32"), "{text}");
        }
    }
}

/// System V passes a vector and a structure of two floats in the same
/// registers: the whole register stays wherever it may be one of them.
#[test]
fn a_vector_passed_on_stays_whole() {
    let store = fixtures::Scratch::new("float_results_passed_whole");
    let image = "passed_numbers/numbers.so";
    for text in both_texts(&store.0, image, "hand_on_depth") {
        assert!(text.contains("double xmm0) {"), "{text}");
    }
    for text in both_texts(&store.0, image, "result_handed_on") {
        assert!(!text.contains("uint128_t"), "{text}");
    }
    for function in [
        "set_corner",
        "hand_corner_on",
        "set_sides",
        "hand_sides_on",
        "either_side",
        "seen",
        "seen_twice",
        "nothing_known",
    ] {
        for text in both_texts(&store.0, image, function) {
            assert!(text.contains("uint128_t xmm0) {"), "{text}");
        }
    }
    for (function, call) in [
        ("hand_corner_on", "set_corner(rdi, /*xmm0*/ xmm0"),
        ("no_corner", "set_corner(rdi, /*xmm0*/ 0"),
        ("either_side", "set_sides(rdi, /*xmm0*/ xmm0"),
        ("seen_twice", "seen(rdi, /*xmm0*/ xmm0"),
    ] {
        for text in both_texts(&store.0, image, function) {
            assert!(text.contains(call), "{call}\n{text}");
        }
    }
    for text in both_texts(&store.0, image, "both_halves") {
        assert!(text.contains("*(uint128_t*)("), "{text}");
        assert!(text.contains("seen(rdi, /*xmm0*/ xmm0)"), "{text}");
    }
}

/// The check of the stack cookie stands between a result in XMM0 and the
/// return, and hides none: two functions return a `float`, and five leave a
/// number in XMM0 that is no result.
#[test]
fn a_cookie_check_hides_no_float_result() {
    let store = fixtures::Scratch::new("float_results_cookie");
    let image = "passed_numbers/cookie.dll";
    for function in ["limit", "last_field"] {
        for text in both_texts(&store.0, image, function) {
            let header = format!("\nfloat {function}(");
            assert!(text.contains(&header), "{text}");
            assert!(!text.contains("return /*?*/"), "{text}");
        }
    }
    for function in ["whole", "same", "sum", "loop", "looked_at"] {
        for header in declared(&store.0, image, function) {
            assert!(!one_number(&header), "{header}");
        }
    }
}

/// MOVSS stores a `float` or the low half of a `double`. Each of the setters
/// here receives a `double`, and its one caller leaves it in another way: a
/// call's result, a converted integer, a changed sign, one of two constants, a
/// result through a pointer, a parameter of its own. None is called a `float`.
#[test]
fn a_stored_half_is_no_float_where_a_caller_is_not_known_to_leave_one() {
    let store = fixtures::Scratch::new("float_results_halves");
    for (image, register) in [
        ("passed_numbers/halves.dll", "xmm1"),
        ("passed_numbers/halves.so", "xmm0"),
    ] {
        for way in ["result", "int", "sign", "choice", "pointer", "received"] {
            for text in both_texts(&store.0, image, &format!("of_{way}")) {
                let header = format!("uint128_t {register}) {{");
                assert!(text.contains(&header), "{text}");
                assert!(!text.contains("float "), "{text}");
                assert!(!text.contains("float*"), "{text}");
            }
            for text in both_texts(&store.0, image, &format!("pass_{way}")) {
                assert!(text.contains(&format!("of_{way}(")), "{text}");
                assert!(!text.contains("/*float*/"), "{text}");
                assert!(!text.contains("_mm_cvtss_f32"), "{text}");
            }
        }
        // This one's callers all leave a `float`. System V: the setter hands the
        // register back to callers that hand it on.
        if image.ends_with(".dll") {
            for text in both_texts(&store.0, image, "set_level") {
                assert!(text.contains(&format!("float {register}) {{")), "{text}");
            }
            for caller in ["level_loaded", "level_result", "level_int", "level_choice"] {
                for text in both_texts(&store.0, image, caller) {
                    assert!(!text.contains("uint128_t"), "{text}");
                }
            }
        }
        // A half the callee computes with keeps the whole result at the call,
        // whether the function called is known or not.
        for caller in ["pass_computed", "pass_given"] {
            for text in both_texts(&store.0, image, caller) {
                assert!(text.contains(&format!(", /*{register}*/ v1)")), "{text}");
                assert!(text.contains("uint128_t v1 = __result_xmm0();"), "{text}");
            }
        }
    }
}

/// The low half of a `double` that no call speaks against is shown as a `float`,
/// with the mark of a guess at the parameter. A `float` that each caller leaves
/// has none, nor has the `double` the debug information gives.
#[test]
fn a_float_no_call_shows_is_marked() {
    let store = fixtures::Scratch::new("float_results_marked");
    for (image, types, register) in [
        (
            "passed_numbers/halves.dll",
            "passed_numbers/halves.pdb",
            "xmm1",
        ),
        (
            "passed_numbers/halves.so",
            "passed_numbers/halves.so",
            "xmm0",
        ),
    ] {
        let marked = [
            "of_nobody",
            "computed",
            "compute_given",
            "compute_received",
            "pass_through",
        ];
        for function in marked {
            // System V: this one may also hand the register back, and shows it whole.
            if function == "of_nobody" && image.ends_with(".so") {
                continue;
            }
            let [stated, readable] = both_texts(&store.0, image, function);
            let header = format!("float {register} /*~*/) {{");
            assert!(stated.contains(&header), "{stated}");
            assert!(readable.contains(&header), "{readable}");
            let counted = "// guesses: 1 marked /*~*/ (float parameter 1)";
            assert!(readable.contains(counted), "{readable}");
        }
        if image.ends_with(".dll") {
            for text in both_texts(&store.0, image, "set_level") {
                assert!(text.contains(&format!("float {register}) {{")), "{text}");
                assert!(!text.contains("/*~*/"), "{text}");
            }
        }
        let typed = fixtures::Scratch::new("float_results_marked_typed");
        load_types(&typed.0, image, types);
        for function in marked {
            for text in both_texts(&typed.0, image, function) {
                assert!(text.contains("double v) {"), "{text}");
                assert!(!text.contains("/*~*/"), "{text}");
            }
        }
    }
}

/// `__vectorcall` passes the members of a vector structure in registers whose
/// integer partner takes another argument: a callee that reads RDX may take XMM1
/// too. The parameter keeps the mark, unless each caller leaves a `float` with
/// nothing above it.
#[test]
fn a_callee_that_takes_both_registers_of_a_position_leaves_the_mark() {
    let store = fixtures::Scratch::new("float_results_pairs");
    let image = "passed_numbers/pairs.dll";
    for (function, parameter) in [
        ("of_nobody@@32", "float xmm1 /*~*/) {"),
        ("of_lanes@@32", "float xmm1 /*~*/) {"),
        ("of_one@@32", "float xmm1) {"),
    ] {
        for text in both_texts(&store.0, image, function) {
            assert!(text.contains(parameter), "{text}");
        }
    }
}

/// `__vectorcall` passes whole vectors where Microsoft x64 has a `float`: a
/// function that also hands the register to one that stores all of it receives
/// no number there, whatever it computes with the low lane.
#[test]
fn a_vector_of_vectorcall_keeps_its_lanes() {
    let store = fixtures::Scratch::new("float_results_vectorcall");
    let image = "passed_numbers/halves.dll";
    for (function, call) in [
        ("both@@24", "set_sides"),
        ("first_kept@@24", "set_sides"),
        ("both_again@@24", "both"),
    ] {
        for text in both_texts(&store.0, image, function) {
            assert!(text.contains("uint128_t xmm1) {"), "{text}");
            assert!(text.contains(call), "{text}");
            assert!(text.contains(", /*xmm1*/ xmm1)"), "{text}");
        }
    }
    // Handed on through a pointer, and no caller is found.
    for text in both_texts(&store.0, image, "through@@32") {
        assert!(!text.contains("/*float*/"), "{text}");
    }
}

/// Where the types say `double` and the code reads the low half as a `float`,
/// the text takes the bits of the half and never the value of the parameter.
#[test]
fn the_low_half_of_a_typed_double_is_read_as_its_bits() {
    for (image, types) in [
        ("passed_numbers/halves.dll", "passed_numbers/halves.pdb"),
        ("passed_numbers/halves.so", "passed_numbers/halves.so"),
    ] {
        let store = fixtures::Scratch::new("float_results_typed_halves");
        load_types(&store.0, image, types);
        for function in [
            "of_result",
            "of_int",
            "of_sign",
            "of_choice",
            "of_pointer",
            "of_received",
            "of_nobody",
            "and_count",
        ] {
            for text in both_texts(&store.0, image, function) {
                assert!(text.contains("double v) {"), "{text}");
                assert!(
                    text.contains("level = *(float*)&v;")
                        || text.contains("level = (uint32_t)__double_bits(v);"),
                    "{text}"
                );
            }
        }
        for text in both_texts(&store.0, image, "computed") {
            assert!(text.contains("*(float*)&v + *(float*)&v;"), "{text}");
        }
        for text in both_texts(&store.0, image, "pass_result") {
            assert!(!text.contains("/*float*/"), "{text}");
            assert!(!text.contains("_mm_cvtss_f32"), "{text}");
        }
        // The caller passes the `double`, whatever the callee reads of it.
        for text in both_texts(&store.0, image, "pass_through") {
            assert!(text.contains("compute_received(t, /*double*/ v)"), "{text}");
        }
        for text in both_texts(&store.0, image, "pass_given") {
            assert!(text.contains(", /*double*/ v1)"), "{text}");
            assert!(!text.contains("/*float*/"), "{text}");
        }
    }
}
