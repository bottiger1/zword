//! Which value a variable of the text holds where it is read, and how often
//! the text reads memory, on `tests/fixtures/shown_values`.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

fn text(store: &std::path::Path, image: &str, function: &str) -> String {
    let image = format!("shown_values/{image}");
    exports::body(&exports::decompile(store, &image, function, &[]))
}

/// The code loads the table entry into the register that held the selector,
/// which a call behind the dispatch is entered with: the `switch` tests the
/// value the range check bounds, not the address of the case.
#[test]
fn a_switch_tests_the_value_its_range_check_bounds() {
    let store = fixtures::Scratch::new("shown_selector");
    // The two sources of a case that meet in one line of the text: `case 9:
    // case 10:` less the 3 the code takes off, and `case 12:`.
    for (image, function, bound, case) in [
        ("sel.dll", "bytes", "", ""),
        ("sel.so", "pick", " > 0xc) {", "case 0xc:"),
    ] {
        let text = text(&store.0, image, function);
        let start = text.find("switch (").expect("a switch");
        let selector = text[start + 8..].split(')').next().unwrap();
        assert!(
            selector.starts_with('v') && selector[1..].bytes().all(|b| b.is_ascii_digit()),
            "{image} {function}: the selector is a variable:\n{text}"
        );
        // The calls behind the range check and behind the table are one, so
        // the source's own `switch` stands there: its cases and a `default`.
        if image == "sel.dll" {
            assert!(text.contains(&format!("{selector} = (uint8_t)")), "{text}");
            for arm in ["case 3:", "case 9: case 0xa:", "case 0xf:", "default:"] {
                assert_eq!(text.matches(arm).count(), 1, "{arm}:\n{text}");
            }
            assert_eq!(text.matches("mix(").count(), 1, "{text}");
            continue;
        }
        // The variable is the one the range check compares, and nothing is
        // assigned to it between the two.
        let check = text
            .find(&format!("if ({selector}{bound}"))
            .unwrap_or_else(|| panic!("{image} {function}: no range check of {selector}:\n{text}"));
        assert!(
            check < start && !text[check..start].contains(&format!("{selector} = ")),
            "{image} {function}: {selector} is overwritten:\n{text}"
        );
        assert!(text[start..].contains(case), "{image} {function}:\n{text}");
    }
}

/// The code loads the object once for all uses of the value, and so does the
/// text: the object may be volatile, or written by another thread.
#[test]
fn a_value_loaded_once_is_read_once() {
    let store = fixtures::Scratch::new("shown_reads");
    for (image, function, read, count) in [
        ("sel.dll", "field", "rcx[2]", 1),
        ("sel.so", "field", "*(uint32_t*)(rdi + 8)", 1),
        ("sel.dll", "uses", "rcx[2]", 1),
        ("sel.so", "uses", "*(uint32_t*)(rdi + 8)", 1),
        // Before the loop and at its end.
        ("sel.dll", "polls", "= g_180003000;", 2),
        ("sel.so", "polls", "= *v1;", 2),
    ] {
        let text = text(&store.0, image, function);
        assert_eq!(
            text.matches(read).count(),
            count,
            "{image} {function}:\n{text}"
        );
        if function == "polls" {
            assert!(!text.contains("(g_180003000") && !text.contains("(*v1"));
            // Declared once, read twice.
            assert!(text.matches("g_180003000").count() <= 3, "{image}:\n{text}");
        }
    }
}
