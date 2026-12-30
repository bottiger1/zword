//! Jump tables of blocks that several comparisons lead to, on
//! `tests/fixtures/joined_table`: what must be shown follows from `copy.asm`.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGE: &str = "joined_table/copy.dll";

/// Row n copies n blocks: `copy64` to `copy16` fall into each other, the
/// last two from the ends the function read first.
#[test]
fn a_table_behind_three_comparisons_is_a_switch() {
    let store = fixtures::Scratch::new("joined_table_copy");
    let whole = exports::decompile(&store.0, IMAGE, "copy_blocks", &[]);
    let text = exports::body(&whole);
    assert!(!text.contains("partial:"), "{text}");
    assert!(!text.contains("__jump_indirect"), "{text}");
    assert!(text.contains("switch ("), "{text}");
    let at = |what: &str| text.find(what).unwrap_or_else(|| panic!("{what}\n{text}"));
    let mut order: Vec<usize> = ["case 4:", "case 3:", "case 2:", "case 1:", "case 0:"]
        .iter()
        .map(|case| at(case))
        .collect();
    let shown = order.clone();
    order.sort_unstable();
    assert_eq!(shown, order, "{text}");
    assert!(!text.contains("case 5:"), "{text}");
    for offset in ["0x40", "0x30", "0x20"] {
        let copy = format!("- {offset})");
        assert_eq!(text[shown[0]..].matches(&copy).count(), 2, "{text}");
    }
}

/// `jne` brings any r8 into the block: the table stays unread.
#[test]
fn a_way_in_that_bounds_nothing_leaves_the_jump() {
    let store = fixtures::Scratch::new("joined_table_loose");
    let text = exports::body(&exports::decompile(&store.0, IMAGE, "copy_loose", &[]));
    assert!(text.contains("__jump_indirect"), "{text}");
    assert!(!text.contains("switch ("), "{text}");
}
