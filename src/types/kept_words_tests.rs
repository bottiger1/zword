use super::*;

/// For each line with `v9 = ` that reads a word of the frame, the lines of
/// `body` that write the word.
fn found(body: &[&str]) -> Vec<Option<Writers>> {
    let mut lines = vec!["uint64_t sub_2000(uint64_t rcx, uint64_t rdx) {"];
    lines.extend(body);
    lines.push("}");
    let codes: Vec<Option<String>> = lines.iter().map(|line| operand::code(line)).collect();
    let order = Lines::read(&lines, 0).unwrap();
    let reads: Vec<(usize, i64)> = codes
        .iter()
        .enumerate()
        .filter_map(|(at, code)| {
            let code = code.as_deref()?;
            let start = code.find("v9 = ")? + "v9 = ".len();
            Some((at, read(code, &(start..code.rfind(';')?))?))
        })
        .collect();
    let writers = writers(&codes, &order, &reads.iter().copied().collect());
    reads
        .iter()
        .map(|read| writers.get(read).cloned())
        .collect()
}

const STORE: &str = "    *(uint64_t*)(rsp - 0x80) = rdx;";
const LOAD: &str = "    v9 = *(uint64_t*)(rsp - 0x80);";

#[test]
fn a_word_read_back_holds_what_the_text_writes_there() {
    let known = |body: &[&str]| found(body)[0].clone().map(|(writers, _)| writers);
    assert_eq!(known(&[STORE, "    f(v3);", LOAD]), Some(vec![1]));
    // Both ways write it.
    let other = "        *(uint64_t*)(rsp - 0x80) = v3;";
    let both = [
        "    if (v3 != 0) {",
        STORE,
        "    } else {",
        other,
        "    }",
        LOAD,
    ];
    assert_eq!(known(&both), Some(vec![2, 4]));
    // Which of two it is, is not asked, nor whether one comes before.
    assert_eq!(known(&[STORE, other, LOAD]), Some(vec![1, 2]));
    assert_eq!(known(&[STORE, LOAD, other]), Some(vec![1, 3]));
    // One way does not: it holds what was there before.
    assert_eq!(known(&["    if (v3 != 0) {", STORE, "    }", LOAD]), None);
    assert_eq!(known(&[LOAD, STORE]), None);
    // A loop comes back to it, and starts without.
    let again = [
        "    do {",
        "    v9 = *(uint64_t*)(rsp - 0x80);",
        STORE,
        "    } while (v9 != 0);",
    ];
    assert_eq!(known(&again), None);
    let started = [STORE, again[0], again[1], other, again[3]];
    assert_eq!(known(&started), Some(vec![1, 4]));
}

#[test]
fn a_word_something_else_may_write_is_not_known() {
    for (line, known) in [
        // Its address, or that of an object that may reach up to it.
        ("    f(rsp - 0x80);", false),
        ("    f(rsp - 0x90);", false),
        ("    v4 = rsp - 0x7c;", false),
        ("    f(&*(uint64_t*)(rsp - 0x80));", false),
        // An object above it, and the stack arguments' home.
        ("    f(rsp - 0x78);", true),
        ("    f(rsp + 8);", true),
        // Part of it, more than it, and what is next to it.
        ("    *(uint32_t*)(rsp - 0x7c) = 0;", false),
        ("    *(uint128_t*)(rsp - 0x88) = v5;", false),
        ("    v4 = *(uint32_t*)(rsp - 0x80);", false),
        ("    *(uint64_t*)(rsp - 0x88) = 0;", true),
        ("    *(uint64_t*)(rsp - 0x78) = 0;", true),
        // Changed in place, inside an expression, or on some runs.
        ("    *(uint64_t*)(rsp - 0x80) += 8;", false),
        ("    v4 = *(uint64_t*)(rsp - 0x80) = 0;", false),
        ("    if (v3 != 0) *(uint64_t*)(rsp - 0x80) = 0;", false),
        // An address that is computed.
        ("    *(uint32_t*)(rsp - 0x40 + v4 * 4) = 0;", false),
        ("    *(uint32_t*)(v4 * 4 + rsp - 0x40) = 0;", false),
        ("    f(rsp);", true),
        ("    v4 = rsp & 0xfffffffffffffff0;", false),
        // Read again, and named in a comment.
        ("    v4 = *(uint64_t*)(rsp - 0x80) + 8;", true),
        ("    f(v4 /* rsp - 0x80 */);", true),
    ] {
        let found = found(&[STORE, line, LOAD]);
        // What is above it may be a part of what holds it.
        let above = line.contains("f(rsp - 0x78)");
        assert_eq!(found[0], known.then(|| (vec![1], above)), "{line}");
    }
}

/// The home of a register argument lies above the return address, with the
/// others: an object there may reach up, one of the frame does not.
#[test]
fn a_home_of_an_argument_is_not_reached_from_the_frame() {
    let store = "    *(uint64_t*)(rsp + 0x10) = rdx;";
    let load = "    v9 = *(uint64_t*)(rsp + 0x10);";
    assert_eq!(
        found(&[store, "    f(rsp - 0x20);", load])[0],
        Some((vec![1], false))
    );
    let above = found(&[store, "    f(rsp + 0x18);", load]);
    assert_eq!(above[0], Some((vec![1], true)));
    assert_eq!(found(&[store, "    f(rsp + 8);", load])[0], None);
    // A stack argument the caller wrote.
    assert_eq!(found(&["    f(v3);", load])[0], None);
}

#[test]
fn a_part_and_a_function_with_a_handler_share_their_frame() {
    for line in [
        "// part of sub_1000: chained unwind record (observed); its text shows this code too",
        "// inferred: registers it reads before writing hold what the code before it left, shown",
        "    // try region 1 begins: exceptions from its calls go to the catch funclets sub_3000",
        "    try { // catch-all region 1",
        "    __continue_in_body(0x1020); // rax = v1",
    ] {
        assert!(shared(line), "{line}");
    }
    assert!(!shared("    v1 = f(v2); // the part of it"));
}
