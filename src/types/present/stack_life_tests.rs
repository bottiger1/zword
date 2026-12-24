use super::*;
use std::collections::HashMap;

fn line_of(text: &str) -> SourceLine {
    SourceLine {
        text: text.to_owned(),
        source: None,
        call_sites: Vec::new(),
        stack_accesses: Vec::new(),
        tokens: Vec::new(),
        frame_store: None,
    }
}

/// What the lines of `body` do with the place `rsp - 0x38` of 0x30 bytes, as
/// a function of them would: `begin` its constructor, `claim` a call that
/// states its class, `part_claim` one that states what its first 8 bytes are,
/// `end` its destructor, and any other call one that states no type.
fn holds(body: &[&str]) -> bool {
    let mut lines = vec!["void f(uint32_t rcx) {"];
    lines.extend(body);
    lines.push("}");
    let order = Lines::read(&lines, 0).expect("the lines are read");
    let mut events = Vec::new();
    for (line, text) in lines.iter().enumerate().skip(1) {
        let source = line_of(text);
        let mut found = Vec::new();
        mentions(line, &source, &HashMap::new(), &HashMap::new(), &mut found);
        for mention in found {
            let last = mention.offset + mention.reach;
            if last <= -0x38 || mention.offset >= -8 {
                continue;
            }
            let before = &text[..mention.start];
            let what = match mention.bytes {
                Some(_) => What::Uses,
                None if before.ends_with("begin(") => What::Begins,
                None if before.ends_with("claim(") => What::Claims,
                None if before.ends_with("end(") => What::Ends,
                None => What::Loose,
            };
            let bytes = match what {
                What::Claims | What::Begins | What::Ends if before.ends_with("part_claim(") => {
                    (-0x38, -0x30)
                }
                What::Claims | What::Begins | What::Ends => (-0x38, -8),
                _ => (mention.offset, last),
            };
            events.push(Event {
                line,
                at: mention.at,
                sure: sure(text, mention.at),
                what,
                bytes: Some(bytes),
                access: mention.access,
            });
        }
    }
    one_object((-0x38, -8), &mut events, &order)
}

#[test]
fn an_object_is_one_between_its_constructor_and_its_destructor() {
    for body in [
        &["    begin(rsp - 0x38);", "    claim(rsp - 0x38);"][..],
        &[
            "    begin(rsp - 0x38);",
            "    *(uint32_t*)(rsp - 0x30) = 1;",
        ],
        // Lent to a function that states no type, and ended.
        &[
            "    begin(rsp - 0x38);",
            "    g(rsp - 0x38);",
            "    end(rsp - 0x38);",
        ],
        // A new one in each round, and on each way.
        &[
            "    while (rcx != 0) {",
            "        begin(rsp - 0x38);",
            "        *(uint32_t*)(rsp - 0x30) = 1;",
            "        end(rsp - 0x38);",
            "    }",
        ],
        &[
            "    if (rcx != 0) {",
            "        begin(rsp - 0x38);",
            "        end(rsp - 0x38);",
            "    } else {",
            "        begin(rsp - 0x38);",
            "        g(rsp - 0x38);",
            "        end(rsp - 0x38);",
            "    }",
        ],
        // Beside it, and in the caller's bytes.
        &[
            "    *(uint64_t*)(rsp - 0x40) = 1;",
            "    *(uint64_t*)(rsp - 8) = 1;",
            "    *(uint64_t*)(rsp + 0x28) = 1;",
            "    begin(rsp - 0x38);",
        ],
        &[
            "    if (begin(rsp - 0x38) != 0) return;",
            "    claim(rsp - 0x38);",
        ],
    ] {
        assert!(holds(body), "{body:#?}");
    }
}

#[test]
fn a_use_outside_of_its_life_is_another_object() {
    let end = "    end(rsp - 0x38);";
    for body in [
        // Before it, after it.
        &["    g(rsp - 0x38);", "    begin(rsp - 0x38);", end][..],
        &[
            "    *(uint32_t*)(rsp - 0x30) = 1;",
            "    begin(rsp - 0x38);",
            end,
        ],
        &["    begin(rsp - 0x38);", end, "    g(rsp - 0x38);"],
        &[
            "    begin(rsp - 0x38);",
            end,
            "    v1 = *(uint32_t*)(rsp - 0x30);",
        ],
        &["    begin(rsp - 0x38);", end, "    claim(rsp - 0x38);"],
        // On the other way.
        &[
            "    if (rcx != 0) {",
            "        begin(rsp - 0x38);",
            "        end(rsp - 0x38);",
            "    } else {",
            "        g(rsp - 0x38);",
            "    }",
        ],
        // Where the ways meet, and where only one of them began it.
        &[
            "    if (rcx != 0) begin(rsp - 0x38);",
            "    g(rsp - 0x38);",
            end,
        ],
        // In the second round.
        &[
            "    begin(rsp - 0x38);",
            "    while (rcx != 0) {",
            "        g(rsp - 0x38);",
            "        end(rsp - 0x38);",
            "    }",
        ],
        // A part of it: wider than the place, from below it, by an index.
        &[
            "    *(uint128_t*)(rsp - 0x40) = 0;",
            "    begin(rsp - 0x38);",
            end,
        ],
        &[
            "    memcpy(rsp - 0x28, rcx, 8);",
            "    begin(rsp - 0x38);",
            end,
        ],
        &[
            "    *(uint8_t*)(rsp + (uint64_t)rcx - 0x20) = 1;",
            "    begin(rsp - 0x38);",
            end,
        ],
        // A copy, or bytes with a length, that run into it.
        &[
            "    memcpy(rsp - 0x60, rcx, 0x40);",
            "    begin(rsp - 0x38);",
            end,
        ],
        &[
            "    fill((uint64_t)(rsp - 0x60), 0x30);",
            "    begin(rsp - 0x38);",
            end,
        ],
        // No destructor says when it ends.
        &["    begin(rsp - 0x38);", "    g(rsp - 0x38);"],
        &["    claim(rsp - 0x38);", "    v1 = rsp - 0x38;"],
    ] {
        assert!(!holds(body), "{body:#?}");
    }
}

/// Bytes written before the first call that takes the object are its members
/// where they come to the call as they are.
#[test]
fn a_store_that_comes_to_the_call_is_the_objects() {
    let x = "    *(float*)(rsp - 0x38) = 1.0f;";
    let y = "    *(float*)(rsp - 0x34) = 2.0f;";
    let claim = "    claim(rsp - 0x38);";
    for body in [
        &[x, y, claim][..],
        &[x, y, "    return claim(rsp - 0x38);"],
        // Wide, and with another place beside it.
        &[
            "    *(uint128_t*)(rsp - 0x38) = 0;",
            "    g(rsp - 0x60);",
            claim,
        ],
        // On both ways, before the branch and in it.
        &[
            x,
            "    if (rcx != 0) {",
            y,
            claim,
            "    } else {",
            "        *(float*)(rsp - 0x34) = 3.0f;",
            claim,
            "    }",
        ],
        // A store of the same bytes takes its turn.
        &[x, "    if (rcx != 0) {", x, "    }", claim],
        // Each round has its call.
        &["    while (rcx != 0) {", x, claim, "    }"],
        // Read back as what it is.
        &[x, "    v1 = *(float*)(rsp - 0x38);", claim],
        // The destructor takes the object too.
        &[x, "    end(rsp - 0x38);"],
    ] {
        assert!(holds(body), "{body:#?}");
    }
    for body in [
        // The function ends without the call, on one way or on each.
        &[x, "    if (rcx != 0) {", claim, "    }"][..],
        &[x, "    if (rcx != 0) return;", claim],
        &[x, "    if (rcx != 0) claim(rsp - 0x38);"],
        &["    if (rcx != 0) {", x, "    } else {", claim, "    }"],
        // A loop without it.
        &[
            x,
            "    while (rcx != 0) {",
            "        g(rcx);",
            "    }",
            claim,
        ],
        // Overwritten by a part, by more, by a store that does not come there.
        &["    *(uint64_t*)(rsp - 0x38) = 1;", y, claim],
        &[x, "    *(uint64_t*)(rsp - 0x38) = 1;", claim],
        &[y, "    *(uint128_t*)(rsp - 0x40) = 0;", claim],
        // Read as another type, another width, or before it is overwritten.
        &[x, "    v1 = *(uint32_t*)(rsp - 0x38);", claim],
        &[x, "    v1 = *(uint8_t*)(rsp - 0x36);", claim],
        &[x, "    v1 = *(float*)(rsp - 0x38);", x, claim],
        // Someone is given the address first, or its constructor runs.
        &[x, "    g(rsp - 0x38);", claim, "    end(rsp - 0x38);"],
        &[x, "    begin(rsp - 0x38);", claim, "    end(rsp - 0x38);"],
        // The call states less than what was stored.
        &[
            "    *(uint8_t*)(rsp - 0x20) = 1;",
            "    part_claim(rsp - 0x38);",
            claim,
        ],
        // An index, and bytes that reach out of the object.
        &["    *(uint8_t*)(rsp + rcx - 0x38) = 1;", claim],
        &["    *(uint8_t*)(rsp - 0x38 + rcx) = 1;", claim],
        &["    *(uint128_t*)(rsp - 0x10) = 0;", claim],
        // After the end nothing is.
        &[x, claim, "    end(rsp - 0x38);", x, claim],
    ] {
        assert!(!holds(body), "{body:#?}");
    }
}

#[test]
fn mentions_have_their_offset_and_size() {
    let held = HashMap::from([("v1", vec![-0x38])]);
    let types = local_types(
        [
            "struct s_1 {",
            "    uint8_t pad_0[8];",
            "    uint16_t field_8;",
            "};",
            "void f(void) {",
            "    struct s_1 local_20;",
            "    uint32_t local_30;",
        ]
        .into_iter(),
    );
    let found = |text: &str| {
        let source = line_of(text);
        let mut out = Vec::new();
        mentions(0, &source, &held, &types, &mut out);
        out.iter()
            .map(|mention| (mention.offset, mention.bytes))
            .collect::<Vec<_>>()
    };
    for (text, expected) in [
        ("    *(uint64_t*)(rsp - 0x20) = 1;", &[(-0x20, Some(8))][..]),
        ("    f((uint64_t)(rsp - 0x20), rsp + 8);", &[(-0x20, None)]),
        (
            "    f(&local_38, local_20.field_8);",
            &[(-0x38, None), (-0x18, Some(2))],
        ),
        (
            "    local_30 = local_40;",
            &[(-0x30, Some(4)), (-0x40, Some(1))],
        ),
        ("    *(uint64_t*)&local_30 = 0;", &[(-0x30, Some(8))]),
        ("    uint32_t local_20;", &[]),
        ("    f(\"rsp - 0x20\" /* rsp - 0x20 */);", &[]),
        ("    v1 = rsp - 0x38;", &[]),
        (
            "    g(v1, *(uint32_t*)(v1 + 8));",
            &[(-0x38, None), (-0x30, Some(4))],
        ),
        ("    if (v1 != 0) {", &[]),
        ("    v2 = rsp - 0x38;", &[(-0x38, None)]),
    ] {
        assert_eq!(found(text), expected, "{text}");
    }
}
