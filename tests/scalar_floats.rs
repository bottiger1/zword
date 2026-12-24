//! Scalar floating-point code reads as arithmetic on
//! `tests/fixtures/scalar_floats`: values that go through registers, slots and
//! 16-byte moves, and the code that looks like those and is not.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGES: [&str; 2] = ["gcc_o2.so", "msvc_o2.dll"];

fn body(store: &std::path::Path, image: &str, function: &str) -> Vec<String> {
    let image = format!("scalar_floats/{image}");
    let text = exports::body(&exports::decompile(
        store,
        &image,
        function,
        &["--readable"],
    ));
    text.lines()
        .skip_while(|line| !(line.contains('(') && line.ends_with('{') && !line.starts_with("//")))
        .take_while(|line| *line != "}")
        .map(str::to_owned)
        .collect()
}

fn names_slot(line: &str) -> bool {
    ["local_", "home_", "slot_", "frame.", "rsp"]
        .iter()
        .any(|name| line.contains(name))
}

/// Differences that are halved, stored and negated: no reader takes one as an
/// integer or a register, also not the note about what a callee may read.
#[test]
fn values_loaded_and_computed_with_are_floats() {
    let store = fixtures::Scratch::new("scalar_floats_values");
    for image in IMAGES {
        let body = body(&store.0, image, "half_size");
        let text = body.join("\n");
        for form in ["_bits", "uint128_t", "__m128"] {
            assert!(!text.contains(form), "{image}: {form}\n{text}");
        }
        assert_eq!(text.matches("] = -v").count(), 3, "{image}\n{text}");
        assert_eq!(text.matches(" * 0.5f").count(), 3, "{image}\n{text}");
    }
}

/// Limits stored in slots and read back at once are the limits.
#[test]
fn a_limit_read_back_from_a_slot_is_the_limit() {
    let store = fixtures::Scratch::new("scalar_floats_limits");
    for image in IMAGES {
        let body = body(&store.0, image, "clamp_slots");
        let text = body.join("\n");
        assert!(!body.iter().any(|line| names_slot(line)), "{image}\n{text}");
        // `r > 0 ? r : 0`: the limit where `r` is a NaN, and +0.0 for -0.0.
        assert!(text.contains(" > 0.0f ? "), "{image}\n{text}");
        assert!(text.contains(" : 0.0f;"), "{image}\n{text}");
        assert!(text.contains(" < 1.0f"), "{image}\n{text}");
    }
    // The home slot holds the product when its address is handed on; the
    // limit before that is no store the callee sees.
    let body = body(&store.0, "msvc_o2.dll", "handed_later");
    let text = body.join("\n");
    assert!(text.contains(" > 0.0f ? "), "{text}");
    let stores = body.iter().filter(|line| line.contains("] = ")).count();
    assert_eq!(stores, 1, "{text}");
    let call = body.iter().position(|line| line.contains("(*rcx)("));
    let after = &body[call.unwrap_or_else(|| panic!("no call\n{text}")) + 1..];
    assert!(after.iter().any(|line| names_slot(line)), "{text}");
}

/// A slot whose constant a callee or another path replaces is read again.
#[test]
fn a_constant_something_else_replaces_is_read_from_its_slot() {
    let store = fixtures::Scratch::new("scalar_floats_replaced");
    for image in IMAGES {
        for function in ["changed_constant", "one_of_two"] {
            let body = body(&store.0, image, function);
            let last = body.last().map(String::as_str).unwrap_or_default();
            assert!(
                last.contains("return ") && names_slot(last),
                "{image} {function}\n{}",
                body.join("\n")
            );
        }
    }
}

/// The status flags of a conversion reach the table jump of a `switch`, whose
/// cases do not read them.
#[test]
fn arithmetic_before_a_table_jump_is_arithmetic() {
    let store = fixtures::Scratch::new("scalar_floats_switch");
    for image in IMAGES {
        let text = body(&store.0, image, "rounded_case").join("\n");
        assert!(!text.contains("__x86_float_"), "{image}\n{text}");
        assert!(!text.contains("mxcsr"), "{image}\n{text}");
        // Rounded by the current mode, not truncated.
        assert!(text.contains("_mm_cvtss_si32("), "{image}\n{text}");
        assert!(text.contains(" - 0.5f"), "{image}\n{text}");
    }
}

/// Lanes compared, or copied and computed with, one by one are numbers; what
/// is only copied, and masks that choose lanes, are not.
#[test]
fn lanes_used_one_by_one_are_numbers() {
    let store = fixtures::Scratch::new("scalar_floats_lanes");
    let text = body(&store.0, "msvc_o2.dll", "overlap").join("\n");
    assert!(!text.contains("_mm_"), "{text}");
    assert_eq!(text.matches("] < r").count(), 6, "{text}");
    // Each of the relations holds if a high end lies below a low one.
    for lane in 0..3 {
        for (a, b) in [("rcx", "rdx"), ("rdx", "rcx")] {
            let relation = format!("{a}[{}] < {b}[{lane}]", lane + 4);
            assert!(text.contains(&relation), "{relation}\n{text}");
        }
    }
    let text = body(&store.0, "msvc_o2.dll", "copy_and_square").join("\n");
    assert!(!text.contains("*(uint128_t*)"), "{text}");
    for image in IMAGES {
        let text = body(&store.0, image, "copy_only").join("\n");
        assert_eq!(text.matches("*(uint128_t*)").count(), 2, "{image}\n{text}");
        let text = body(&store.0, image, "smaller").join("\n");
        assert!(text.contains("_mm_cmplt_ps("), "{image}\n{text}");
    }
}

/// What was tested before a call is no argument of it, and a product takes
/// the number a callee leaves in a slot, not its bits.
#[test]
fn a_slot_read_in_a_product_after_a_call_is_a_number() {
    let store = fixtures::Scratch::new("scalar_floats_after_call");
    for options in [&["--readable"][..], &[]] {
        for image in IMAGES {
            let text = exports::body(&exports::decompile(
                &store.0,
                &format!("scalar_floats/{image}"),
                "test_then_call",
                options,
            ));
            assert!(!text.contains("rax="), "{image}\n{text}");
            let last = text.lines().rev().find(|line| line.contains(" > "));
            let last = last.unwrap_or_else(|| panic!("no comparison\n{text}"));
            assert!(last.contains(" * "), "{image}\n{text}");
            assert!(!last.contains("*(uint32_t*)"), "{image}\n{text}");
        }
    }
}

/// Four floats that are copied, squared and added are numbers although the
/// registers still hold them at a call: the call takes the sum alone.
#[test]
fn what_is_left_in_a_register_at_a_call_keeps_no_vector() {
    let store = fixtures::Scratch::new("scalar_floats_left");
    let text = body(&store.0, "msvc_o2.dll", "copy_and_length").join("\n");
    assert!(!text.contains("*(uint128_t*)"), "{text}");
    assert_eq!(text.matches("rcx->").count(), 4, "{text}");
    let call = text.lines().find(|line| line.contains("sub_"));
    let call = call.unwrap_or_else(|| panic!("no call\n{text}"));
    let arguments = &call[call.find("sub_").unwrap_or(0)..];
    assert_eq!(arguments.matches("/*float*/").count(), 1, "{text}");
    assert!(!arguments.contains(','), "{text}");
}

/// C converts a `float` to an integer by its value: where the bits of one are
/// returned or kept in an integer the text says so, and a comparison takes
/// the numbers.
#[test]
fn bits_and_numbers_are_told_apart() {
    let store = fixtures::Scratch::new("scalar_floats_bits");
    for image in IMAGES {
        // `v` or `-v` against `-v`, whichever path a return is on.
        let text = body(&store.0, image, "mirrored_lane").join("\n");
        for line in text.lines().filter(|line| line.contains("return ")) {
            assert!(line.contains(" > "), "{image}\n{text}");
            assert!(!line.contains("_bits("), "{image}\n{text}");
        }
        // `case 5: return bits_of(scale * (b->low[2] + y));`
        let text = body(&store.0, image, "bits_of_a_product").join("\n");
        let product = text.lines().find(|line| line.contains(" * "));
        let product = product.unwrap_or_else(|| panic!("no product\n{text}"));
        assert!(product.contains("__float_bits("), "{image}\n{text}");
        // `return 5.0f;`, whatever the header says XMM0 holds.
        let text = body(&store.0, image, "constant_or_lane").join("\n");
        let number = text.lines().next().is_some_and(|line| {
            let head = line.split("constant_or_lane").next().unwrap_or_default();
            head.contains("float") || head.contains("auto")
        });
        let constant = text.lines().find(|line| line.contains("5.0f"));
        let constant = constant.unwrap_or_else(|| panic!("no constant\n{text}"));
        assert!(
            number || constant.contains("__float_bits(5.0f"),
            "{image}\n{text}"
        );
    }
    let text = body(&store.0, "kept_float.so", "clamped_over_a_call").join("\n");
    let kept = text.lines().find(|line| line.ends_with("xmm0;"));
    assert!(
        kept.is_none_or(|line| line.trim_start().starts_with("float ")),
        "{text}"
    );
}

/// The lane a call takes and the function returns stays the result: that the
/// call reads the register makes it no leftover.
#[test]
fn a_lane_handed_to_a_call_is_still_returned() {
    let store = fixtures::Scratch::new("scalar_floats_handed");
    for image in IMAGES {
        let text = exports::body(&exports::decompile(
            &store.0,
            &format!("scalar_floats/{image}"),
            "lane_handed_on",
            &["--readable"],
        ));
        assert!(!text.contains("// partial"), "{image}\n{text}");
        let text = body(&store.0, image, "lane_handed_on").join("\n");
        let result = text.lines().find(|line| line.contains("return "));
        let result = result.unwrap_or_else(|| panic!("no result\n{text}"));
        assert!(!result.contains("/*?*/"), "{image}\n{text}");
        let argument = text.lines().find(|line| line.contains("_root("));
        let argument = argument.or_else(|| text.lines().find(|line| line.contains(" sub_")));
        let lane = result.trim_end_matches(';').rsplit(' ').next();
        assert!(
            argument.is_some_and(|call| call.contains(lane.unwrap_or("?"))),
            "{image}\n{text}"
        );
    }
}

/// Microsoft x64 hands the arguments from the fifth on over on the stack.
/// Where the callee computes with them they are numbers in the call as they
/// are in its header; an integer parameter takes the bits of one.
#[test]
fn numbers_on_the_stack_are_handed_over_as_numbers() {
    let store = fixtures::Scratch::new("scalar_floats_stack");
    let text = body(&store.0, "msvc_o2.dll", "numbers_on_the_stack").join("\n");
    let call = text.lines().find(|line| line.contains(" sub_"));
    let call = call.unwrap_or_else(|| panic!("no call\n{text}"));
    assert_eq!(call.matches("/*float*/").count(), 7, "{text}");
    assert!(!text.contains("_bits("), "{text}");
    let callee = &call[call.find("sub_").unwrap_or(0)..];
    let callee = callee[..callee.find('(').unwrap_or(0)].replace("sub_", "0x");
    let header = body(&store.0, "msvc_o2.dll", &callee).swap_remove(0);
    for slot in ["float stack_28", "float stack_30", "float stack_38"] {
        assert!(header.contains(slot), "{header}");
    }

    let text = body(&store.0, "msvc_o2.dll", "bits_on_the_stack").join("\n");
    assert_eq!(text.matches("/*float*/").count(), 4, "{text}");
    assert_eq!(text.matches("__float_bits(").count(), 1, "{text}");
}

/// `(float)x` of an unsigned integer is one conversion, not the sum of two
/// halves the compiler writes for the integers a signed one would misread.
#[test]
fn an_unsigned_integer_is_converted_as_one() {
    let store = fixtures::Scratch::new("scalar_floats_unsigned");
    for image in IMAGES {
        for (function, cast) in [
            ("unsigned_to_float", "(float)(uint64_t)"),
            ("unsigned_to_double", "(double)(uint64_t)"),
        ] {
            let text = body(&store.0, image, function).join("\n");
            assert!(text.contains(cast), "{image}\n{text}");
            assert!(!text.contains(" + "), "{image}\n{text}");
        }
    }
}

/// The sign MOVMSKPD takes from the lower of two equal lanes.
#[test]
fn the_sign_of_a_lane_is_a_test_of_the_number() {
    let store = fixtures::Scratch::new("scalar_floats_sign");
    for image in IMAGES {
        for function in ["step_up", "step_up_scaled"] {
            let text = body(&store.0, image, function).join("\n");
            assert_eq!(text.matches("signbit(").count(), 1, "{image}\n{text}");
            assert!(text.contains(") == 0)"), "{image}\n{text}");
            for form in ["_mm_", "__m128"] {
                assert!(!text.contains(form), "{image}\n{text}");
            }
        }
    }
}

/// Two numbers loaded at once: those that are computed with are numbers, and
/// a copy stays one move.
#[test]
fn half_of_two_numbers_is_a_number() {
    let store = fixtures::Scratch::new("scalar_floats_halves");
    for image in IMAGES {
        let text = body(&store.0, image, "length_of_copy").join("\n");
        assert!(!text.contains("__float_from_bits("), "{image}\n{text}");
        assert!(!text.contains(">> 32"), "{image}\n{text}");
        let text = body(&store.0, image, "copy_pair").join("\n");
        assert!(text.contains("uint64_t v1 = "), "{image}\n{text}");
        assert!(!text.contains("float"), "{image}\n{text}");
    }
}

/// `__float_bits` gives an unsigned integer. The bits of a number compared or
/// shifted as a signed one need a cast, and their sign is `signbit`.
#[test]
fn the_bits_of_a_number_are_signed_where_the_code_reads_them_so() {
    let store = fixtures::Scratch::new("scalar_floats_signed_bits");
    for image in IMAGES {
        for name in ["below_zero", "sign_spread", "bits_below"] {
            let text = body(&store.0, image, name).join("\n");
            assert!(
                text.contains("__float_bits(") || text.contains("signbit("),
                "{image}\n{text}"
            );
            for (at, _) in text.match_indices("__float_bits(") {
                assert!(text[..at].ends_with("(int32_t)"), "{image}\n{text}");
            }
        }
    }
}

/// The sign of a pair of lanes is taken from the number they are made of; the
/// register with the pair is read all the same, so it is not the result.
#[test]
fn a_register_whose_sign_is_taken_is_not_the_result() {
    let store = fixtures::Scratch::new("scalar_floats_sign_read");
    for image in IMAGES {
        let text = body(&store.0, image, "sign_counted").join("\n");
        assert!(text.contains("signbit("), "{image}\n{text}");
        assert!(!text.contains("return /*?*/ /*xmm0*/"), "{image}\n{text}");
        let header = text.lines().next().unwrap_or_default();
        assert!(
            !header.contains("uint128_t sign_counted"),
            "{image}\n{text}"
        );
    }
}
