//! What the text claims of a constant that equals an address of the image,
//! on `tests/fixtures/number_or_address` and `number_beside_address`, and of a read whose value the code
//! does not use, on `tests/fixtures/unread_loads`.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

fn text(store: &std::path::Path, image: &str, function: &str) -> String {
    exports::body(&exports::decompile(store, image, function, &["--no-pdb"]))
}

/// The loader moves these images, and no relocation patches the code: the
/// numbers of the source, which lie inside the table's addresses, are
/// numbers.
#[test]
fn a_number_equal_to_an_address_stays_a_number() {
    let store = fixtures::Scratch::new("number_moved");
    for image in ["num.so", "num.dll"] {
        for (function, shown) in [
            ("added", " + 0x15678;"),
            ("passed", "taken(0x15678, "),
            ("chosen", "0x15678"),
            ("limit", "0x1567"),
        ] {
            let text = text(&store.0, &format!("number_or_address/{image}"), function);
            assert!(text.contains(shown), "{image} {function}:\n{text}");
            assert!(
                !text.contains("table") && !text.contains("g_"),
                "{image} {function} names an address:\n{text}"
            );
        }
    }
}

/// The address of an instruction's memory operand says nothing of its other
/// numbers: the sixteen bits a `movzx` keeps are 0xffff also where the operand
/// lies just below that address, and a comparison is with the number of the
/// source, though it is the operand's own address or lies in the object.
#[test]
fn a_number_beside_the_address_of_its_instruction_stays_a_number() {
    let store = fixtures::Scratch::new("number_beside");
    for (image, level) in [("beside.so", 0xe000), ("beside.dll", 0x13000)] {
        let show = |function| {
            text(
                &store.0,
                &format!("number_beside_address/{image}"),
                function,
            )
        };
        // Each reads one element of `cells`, all sixteen bits of it.
        for function in ["widened", "joined", "added", "above", "same", "kept"] {
            let text = show(function);
            assert!(
                !text.contains("(uint32_t)&") && !text.contains("0xffff"),
                "{image} {function}:\n{text}"
            );
        }
        for (function, wanted) in [
            ("level_at", format!(" == {:#x};", level + 0x10)),
            ("level_past", format!(" > {:#x};", level + 0x14)),
            ("level_bits", format!(" & {:#x}) != 0;", level + 0x14)),
        ] {
            let text = show(function);
            assert!(text.contains(&wanted), "{image} {function}:\n{text}");
        }
    }
}

/// An address the code computes (RIP-relative) keeps its name, alone, with
/// an offset, and where two of them are stored together.
#[test]
fn an_address_the_code_computes_keeps_its_name() {
    let store = fixtures::Scratch::new("number_proven");
    for (image, function, names) in [
        ("num.so", "keep", ["&table + 0x400)", "&table + 0x800)"]),
        ("num.so", "passed_address", ["&table + 0xc00)", "taken("]),
        ("num.so", "read_table", ["&table + 0x14)", "&table /*"]),
        ("num.dll", "keep", ["&g_13400;", "&g_13800;"]),
        ("num.dll", "passed_address", ["taken(&g_13c00, ", "+ 1"]),
        ("num.dll", "read_table", ["g_13014", "rcx"]),
        ("fixed.dll", "keep", ["&g_403400;", "&g_403800;"]),
        ("fixed.dll", "passed_address", ["taken(&g_403c00, ", "+ 1"]),
    ] {
        let text = text(&store.0, &format!("number_or_address/{image}"), function);
        for name in names {
            assert!(text.contains(name), "{image} {function}: {name}\n{text}");
        }
    }
}

/// At a fixed address nothing tells `x + 0x415678` from `(u64)&table + ..`:
/// the number is right either way, and the name only a comment. What the
/// code reads through is an address.
#[test]
fn a_fixed_image_names_an_unproven_address_in_a_comment() {
    let store = fixtures::Scratch::new("number_fixed");
    for (function, shown) in [
        ("added", "rdi + 0x415678 /* &table + 0x12678 */;"),
        ("passed", "taken(0x415678 /* &table + 0x12678 */, rdi)"),
        ("keep", " = 0x403400 /* &table + 0x400 */;"),
        (
            "passed_address",
            "taken(0x403c00 /* &table + 0xc00 */, rdi)",
        ),
        ("read_table", "(uint64_t)&table /* 0x403000 */"),
    ] {
        let text = text(&store.0, "number_or_address/fixed.elf", function);
        assert!(text.contains(shown), "{function}:\n{text}");
    }
    for function in ["added", "passed", "chosen"] {
        let text = text(&store.0, "number_or_address/fixed.dll", function);
        assert!(text.contains("0x415678") && !text.contains("g_"), "{text}");
    }
}

/// A compiler keeps a load nothing reads only for its effect: the text makes
/// it as often as the source does, in the loop, on the arm, twice in a row.
#[test]
fn a_read_nothing_uses_stays_in_the_text() {
    let store = fixtures::Scratch::new("unread_loads");
    for image in ["dev.so", "dev.dll"] {
        let show = |function| text(&store.0, &format!("unread_loads/{image}"), function);

        // g++ unrolls the loop once and steps over an odd count.
        let drain = show("drain");
        let reads = if image == "dev.so" { 3 } else { 1 };
        assert_eq!(drain.matches("->field_c;").count(), reads, "{drain}");
        let body = &drain[drain.find("do {").unwrap()..drain.rfind("while (").unwrap()];
        assert_eq!(body.matches("->field_c;").count(), reads, "{drain}");

        let acknowledge = show("acknowledge");
        let arm = acknowledge.find("->field_8 > 3").unwrap();
        let read = acknowledge.find("->field_c;").unwrap();
        let end = acknowledge.find("->field_4 = 1;").unwrap();
        assert!(arm < read && read < end, "{acknowledge}");

        let twice = show("twice");
        let reads = twice.matches("->field_0;").count();
        assert_eq!(reads, 2, "{twice}");

        let narrow = show("narrow");
        assert!(
            narrow.contains("uint8_t v1 = ") && narrow.contains("uint16_t v2 = "),
            "{narrow}"
        );

        let global = show("global");
        assert!(global.contains("uint32_t v1 = "), "{global}");
    }
}

/// The readable view declares a function `void` whose value no caller reads:
/// the reads that leave it in EAX on the two ways are still made.
#[test]
fn a_function_that_returns_nothing_keeps_its_last_read() {
    let store = fixtures::Scratch::new("quiet_loads");
    for image in ["quiet.so", "quiet.dll"] {
        let image = format!("unread_loads/{image}");
        let calling = text(&store.0, &image, "calls_settle");
        let at = calling.find("sub_").unwrap() + 4;
        let digits = calling[at..].find('(').unwrap();
        let address = format!("0x{}", &calling[at..at + digits]);
        let shown = exports::body(&exports::decompile(
            &store.0,
            &image,
            &address,
            &["--no-pdb", "--readable"],
        ));
        assert!(shown.contains("->field_4 = 5;"), "{image}:\n{shown}");
        for read in ["->field_c;", "->field_0;"] {
            assert!(shown.contains(read), "{image}:\n{shown}");
        }
    }
}

/// A pointer that is one known function or object names it where a call or a
/// store goes through it, also by way of a variable: its number at link time
/// is not its address where the image is loaded.
#[test]
fn a_known_pointer_is_named_where_the_code_goes_through_it() {
    let store = fixtures::Scratch::new("known_pointer");
    for (image, function, named) in [
        ("pointer.so", "known", "(*mixed"),
        ("pointer.so", "held", "(uint64_t)mixed"),
        ("pointer.dll", "held", "(uint64_t)sub_"),
        ("chosen.so", "chosen", "(uint64_t)sub_"),
        ("chosen.so", "placed", "&g_"),
        ("chosen.dll", "placed", "&g_"),
    ] {
        let text = text(&store.0, &format!("moved_addresses/{image}"), function);
        assert!(text.contains(named), "{image} {function}:\n{text}");
        // An address of these images has four digits, or nine.
        let bare = text.lines().any(|line| {
            line.split_once(" = 0x")
                .is_some_and(|(_, number)| number.trim_end_matches(';').len() >= 4)
        });
        assert!(
            !bare && !text.contains("(*0x"),
            "{image} {function}:\n{text}"
        );
    }
}

/// A read whose value the code uses is made once, for that use, and one of
/// the function's own frame has no reader but the function.
#[test]
fn a_read_the_code_uses_gets_no_statement() {
    let store = fixtures::Scratch::new("read_loads");
    for image in ["dev.so", "dev.dll"] {
        for function in ["wait", "sum", "local"] {
            let text = text(&store.0, &format!("unread_loads/{image}"), function);
            let unread = text
                .lines()
                .filter_map(|line| line.trim().strip_prefix("uint32_t v"))
                .filter_map(|line| line.split_once(" = "))
                .find(|(number, _)| text.matches(&format!("v{number}")).count() == 1);
            assert_eq!(unread, None, "{image} {function}:\n{text}");
        }
    }
}

/// Where the loader moves the image, a number made from an address of it is
/// known only if it is the address and a distance, a place in a page or the
/// distance of two of them. Every other computation stays one on the symbol,
/// also one that keeps the distance from it (`(u64)bytes | 1`): the object
/// that lies there is not what the source computes.
#[test]
fn a_computation_on_a_moved_address_is_no_number() {
    let store = fixtures::Scratch::new("moved_addresses");
    for (image, bytes, words) in [
        ("moved.so", "(uint64_t)&bytes", "(uint64_t)&words"),
        (
            "moved.dll",
            "(uint64_t)&g_180003010",
            "(uint64_t)&g_180027010",
        ),
    ] {
        for (function, symbol, rest) in [
            ("aligned", "(uint64_t)&", " & 0xffffffffffff0000"),
            ("tagged_high", bytes, " | 0x8000000000000000"),
            ("high_half", bytes, " >> 0x20"),
            ("page_number", bytes, " >> 0xc"),
            ("shifted", bytes, " << 4"),
            ("inverted", bytes, " ^ 0xffffffffffffffff"),
            ("hashed", words, " * 3"),
            ("above", bytes, "0x100000000"),
        ] {
            let text = text(&store.0, &format!("moved_addresses/{image}"), function);
            assert!(
                text.contains(symbol) && text.contains(rest),
                "{image} {function}:\n{text}"
            );
        }
        let show = |function| text(&store.0, &format!("moved_addresses/{image}"), function);
        assert!(show("distance").contains("return 0x800;"));
        // The function `triple` lies below 0x10000 in the ELF file and may lie
        // anywhere in memory: `x & triple` has bits above the lowest 16.
        for function in ["upper_bits", "cleared_word", "cleared_word_after_a_branch"] {
            let text = show(function);
            let anded = text.contains("& (uint64_t)triple")
                || text.contains("& (uint64_t)sub_180001000")
                || text.contains("(uint64_t)triple &");
            assert!(anded, "{image} {function}:\n{text}");
        }
        if image == "moved.so" {
            let text = show("header");
            assert!(text.contains("return (uint64_t)&"), "{text}");
        }
        // The number of the source is still there, on the address it adds to.
        let elf = image == "moved.so";
        for (function, shown) in [
            (
                "aligned_in_page",
                if elf {
                    "((uint64_t)&bytes + 0x3f) & 0xffffffffffffffc0;"
                } else {
                    "(uint64_t)&g_18000304f & 0xffffffffffffffc0;"
                },
            ),
            (
                "tagged_low",
                if elf {
                    "(uint64_t)&bytes | 1;"
                } else {
                    "(uint64_t)&g_180003010 | 1;"
                },
            ),
        ] {
            let text = show(function);
            // Without the address the note beside a symbol gives.
            let plain = text
                .replace(" /* 0x484f */", "")
                .replace(" /* 0x4810 */", "");
            assert!(plain.contains(shown), "{image} {function}:\n{text}");
        }
    }
}

/// The address of a function that no table names, in a stripped image:
/// inferred to start one, as the text says.
#[test]
fn a_moved_address_of_code_prints_as_the_function_there() {
    let store = fixtures::Scratch::new("moved_code");
    let text = text(&store.0, "moved_addresses/moved.dll", "hook");
    assert!(
        text.contains("*rcx = (uint64_t)sub_180001000 /* inferred function start */;"),
        "{text}"
    );
}

/// The number of vector registers a call passes is read from AL, which a
/// load just before the call may have written: that makes it no argument.
#[test]
fn a_read_before_a_call_stays_in_the_text() {
    let store = fixtures::Scratch::new("read_before_call");
    let text = text(&store.0, "moved_addresses/moved.so", "read_then_call");
    assert!(text.contains(" = *(uint32_t*)"), "{text}");
}

/// `t = (float)v; .. if (.. || (v = p->kind[i]) > 2 || t < p->weight)`: the
/// comparison is with the number of the old `v`, so it stays a variable set
/// before the condition.
#[test]
fn a_number_stays_before_the_condition_that_changes_what_it_is_of() {
    let store = fixtures::Scratch::new("number_read_late");
    let text = exports::body(&exports::decompile(
        &store.0,
        "number_read_late/late.so",
        "converted_compared",
        &["--no-pdb", "--readable"],
    ));
    let (before, condition) = text
        .split_once("if (")
        .and_then(|(before, rest)| Some((before, rest.split_once(") {\n")?.0)))
        .expect(&text);
    let (tests, number) = condition.rsplit_once(" > ").expect(&text);
    let assigned = tests
        .split_once(" = *")
        .and_then(|(left, _)| left.rsplit_once('('))
        .expect(&text)
        .1;
    assert!(
        before.contains(&format!("float {number} = (float){assigned};")),
        "{text}"
    );
}

/// The same with `t` returned: the number of the old `v`, set before the read
/// that changes `v`, is what the function returns.
#[test]
fn a_number_returned_is_the_one_before_the_change() {
    let store = fixtures::Scratch::new("number_read_returned");
    let text = exports::body(&exports::decompile(
        &store.0,
        "number_read_late/late.so",
        "converted_first",
        &["--no-pdb", "--readable"],
    ));
    assert!(text.contains("/*?*/ float converted_first("), "{text}");
    let (before, after) = text.split_once("+ 0x48);").expect(&text);
    let changed = before
        .rsplit_once(" = *")
        .and_then(|(left, _)| left.rsplit_once(' '))
        .expect(&text)
        .1;
    let (_, returned) = after.rsplit_once("return /*?*/ ").expect(&text);
    let number = returned.split_once(';').expect(&text).0;
    assert!(
        before.contains(&format!("{number} = (float){changed};")),
        "{text}"
    );
}

/// `t = p->weight + p->load; return taken(drained(p), t);`: `drained` changes
/// `weight`, and C orders no two arguments, so `t` is read before the call.
#[test]
fn a_number_stays_before_a_call_among_the_arguments_that_take_it() {
    let store = fixtures::Scratch::new("number_read_call");
    let text = exports::body(&exports::decompile(
        &store.0,
        "number_read_late/late.so",
        "before_a_call",
        &["--no-pdb", "--readable"],
    ));
    let (_, body) = text.split_once("float v1 = rdi[2] + rdi[3];").expect(&text);
    let (_, taken) = body.split_once("sub_1000(rdi)").expect(&text);
    assert!(
        taken.contains("v1);") && !taken.contains("rdi[2]"),
        "{text}"
    );
}
