use super::*;
use crate::decompile::tail_copies::tree_of;

fn lines(body: &str) -> Vec<String> {
    std::iter::once("void f(uint64_t rcx, uint64_t rdx) {")
        .chain(body.lines())
        .chain(["}"])
        .map(str::to_owned)
        .collect()
}

fn left(body: &str) -> String {
    let lines = lines(body);
    let mut tree = tree_of(&lines[0], &lines[1..]).expect("a tree");
    let own = ["rcx".to_owned(), "rdx".to_owned()];
    apply(&mut tree, &own, &Bools::default());
    printed(&tree).join("\n")
}

fn stays(body: &str) {
    assert_eq!(left(body), body);
}

#[test]
fn what_follows_a_break_is_the_other_arm() {
    let body = "    uint64_t v1;
    do {
        if (rcx == 0) {
            v1 = 1;
            break;
        }
        v1 = sub_1000(rcx);
    } while (0);
    sub_2000(v1);";
    let now = "    uint64_t v1;
    if (rcx == 0) {
        v1 = 1;
    } else {
        v1 = sub_1000(rcx);
    }
    sub_2000(v1);";
    assert_eq!(left(body), now);
}

#[test]
fn a_test_that_only_breaks_is_turned() {
    let body = "    do {
        sub_1000(rcx);
        if (rcx == 0) break;
        sub_1100(rcx);
        return;
    } while (0);
    sub_2000(rdx);";
    let now = "    sub_1000(rcx);
    if (rcx != 0) {
        sub_1100(rcx);
        return;
    }
    sub_2000(rdx);";
    assert_eq!(left(body), now);
}

#[test]
fn breaks_in_a_row_are_a_chain() {
    let body = "    uint64_t v1;
    do {
        if (rcx == 0) {
            v1 = 1;
            break;
        }
        if (rcx == 7) {
            v1 = sub_1000(rcx);
            break;
        }
        v1 = 3;
    } while (0);
    sub_2000(v1);";
    let now = "    uint64_t v1;
    if (rcx == 0) {
        v1 = 1;
    } else if (rcx == 7) {
        v1 = sub_1000(rcx);
    } else {
        v1 = 3;
    }
    sub_2000(v1);";
    assert_eq!(left(body), now);
}

/// `sub_1200` runs behind the arm that has the `break`, and where `rcx` is 0:
/// it would have to stand twice.
#[test]
fn an_arm_that_breaks_and_runs_on_stays() {
    stays(
        "    do {
        if (rcx != 0) {
            if (rdx == 0) break;
            sub_1100(rcx);
        }
        sub_1200(rdx);
    } while (0);
    sub_2000(rdx);",
    );
}

/// The `break`s of a loop and of a `switch` in the block are theirs.
#[test]
fn the_breaks_of_a_loop_in_it_stay() {
    let body = "    do {
        while (true) {
            if (sub_1000(rcx) == 0) break;
        }
        if (rcx == 0) break;
        switch (rcx) {
        case 1:
            sub_1100(rcx);
            break;
        default:
            return;
        }
        return;
    } while (0);
    sub_2000(rdx);";
    let now = "    while (true) {
        if (sub_1000(rcx) == 0) break;
    }
    if (rcx != 0) {
        switch (rcx) {
        case 1:
            sub_1100(rcx);
            break;
        default:
            return;
        }
        return;
    }
    sub_2000(rdx);";
    assert_eq!(left(body), now);
}

#[test]
fn the_one_break_takes_in_what_is_behind() {
    let body = "    do {
        if (rcx != 0) {
            sub_1000(rcx);
            if (rdx == 0) break;
            sub_1100(rcx);
        }
        sub_1200(rdx);
        return;
    } while (0);
    sub_2000(rdx);
    return;";
    let now = "    if (rcx != 0) {
        sub_1000(rcx);
        if (rdx == 0) {
            sub_2000(rdx);
            return;
        }
        sub_1100(rcx);
    }
    sub_1200(rdx);
    return;";
    assert_eq!(left(body), now);
}

/// The block stands in a loop: the `break` behind it is the loop's.
#[test]
fn a_break_of_the_loop_around_it_stays_one() {
    let body = "    while (true) {
        do {
            if (rcx != 0) {
                if (sub_1000(rcx) == 0) break;
                sub_1100(rcx);
            }
            sub_1200(rdx);
            return;
        } while (0);
        if (sub_2000(rdx) == 0) continue;
        sub_2100(rdx);
        break;
    }
    sub_2200(rcx);";
    let now = "    while (true) {
        if (rcx != 0) {
            if (sub_1000(rcx) == 0) {
                if (sub_2000(rdx) == 0) continue;
                sub_2100(rdx);
                break;
            }
            sub_1100(rcx);
        }
        sub_1200(rdx);
        return;
    }
    sub_2200(rcx);";
    assert_eq!(left(body), now);
}

/// `while (size < need) size *= 2;` of a buffer that grows, where the test
/// stands on each way in.
const GROWS: &str = "    uint64_t v1 = sub_1000(rcx);
    uint64_t v2;
    do {
        if (v1 == 0) {
            if (rdx > 4) {
                v1 = 4;
                break;
            }
            v1 = 4;
            v2 = 0x20;
        } else {
            if (v1 < rdx) break;
            v2 = v1 << 3;
        }
    L_1000:
        uint64_t v3 = sub_1100(v2);
        sub_1200(v1, v3);
        return;
    } while (0);
    do {
        v1 *= 2;
    } while (v1 < rdx);
    v2 = v1 << 3;
    goto L_1000;";

/// (No type is known here, so `>=` would not be certain.)
#[test]
fn what_jumps_back_into_the_block_changes_places() {
    let now = "    uint64_t v1 = sub_1000(rcx);
    uint64_t v2;
    do {
        if (v1 == 0) {
            if (rdx > 4) {
                v1 = 4;
            } else {
                v1 = 4;
                v2 = 0x20;
                break;
            }
        } else if (!(v1 < rdx)) {
            v2 = v1 << 3;
            break;
        }
        do {
            v1 *= 2;
        } while (v1 < rdx);
        v2 = v1 << 3;
    } while (0);
    uint64_t v3 = sub_1100(v2);
    sub_1200(v1, v3);
    return;";
    assert_eq!(left(GROWS), now);
}

/// A variable of the block that the lines behind the label read is not seen
/// outside it.
#[test]
fn a_variable_of_the_block_keeps_it() {
    let body = GROWS
        .replace(
            "    do {\n        if (v1 == 0)",
            "    do {\n        uint64_t v4 = sub_1300(rcx);\n        if (v1 == 0)",
        )
        .replace("sub_1200(v1, v3)", "sub_1200(v4, v3)");
    assert!(body.contains("v4 = ") && body.contains("(v4, "));
    stays(&body);
}

/// C++ refuses the jump past `v5 = ..` once it stands in the outer list.
#[test]
fn no_jump_passes_a_first_value_that_it_did_not_pass() {
    let body = "    if (rdx == 9) goto L_2000;
    do {
        uint64_t v5 = sub_1000(rcx);
        if (v5 == 0) break;
        sub_1100(v5);
        return;
    } while (0);
L_2000:
    sub_2000(rdx);";
    stays(body);
    let free = body
        .replace("    if (rdx == 9) goto L_2000;\n", "")
        .replace("L_2000:\n", "");
    assert!(!left(&free).contains("while (0)"));
}

/// Two variables of one name, one of them in the block.
#[test]
fn a_name_that_stands_twice_keeps_the_block() {
    stays(
        "    do {
        uint64_t v5 = sub_1000(rcx);
        if (v5 == 0) break;
        sub_1100(v5);
        return;
    } while (0);
    uint64_t v5 = sub_1200(rdx);
    sub_2000(v5);",
    );
}

/// `rcx < rdx` of two floating-point numbers and its opposite are both false
/// for a NaN.
#[test]
fn a_test_is_turned_as_a_whole() {
    let body = "    do {
        float v1 = sub_1000(rcx);
        if (v1 < 2.0f) break;
        sub_1100(rcx);
        return;
    } while (0);
    sub_2000(rdx);";
    assert!(left(body).contains("if (!(v1 < 2.0f)) {"));
}

/// A test whose arms are empty then would be gone, and the call in it.
#[test]
fn a_test_nothing_hangs_on_stays() {
    stays(
        "    do {
        sub_1100(rcx);
        if (sub_1000(rcx) == 0) break;
    } while (0);
    sub_2000(rdx);",
    );
}

/// A `continue` leaves the block, and no loop around it is known here.
#[test]
fn a_continue_keeps_the_block() {
    stays(
        "    while (sub_1000(rcx) != 0) {
        do {
            if (rcx == 0) {
                sub_1100(rcx);
                break;
            }
            if (rdx == 0) continue;
            sub_1200(rcx);
        } while (0);
        sub_2000(rdx);
    }",
    );
}

/// The code in the block behind a jump to it comes to the same place.
#[test]
fn a_label_in_the_block_keeps_its_jumps() {
    let body = "    do {
        if (rcx == 0) {
            sub_1000(rcx);
            break;
        }
    L_1000:
        sub_1100(rcx);
        return;
    } while (0);
    if (sub_2000(rdx) != 0) goto L_1000;
    return;";
    let now = "    if (rcx == 0) {
        sub_1000(rcx);
    } else {
    L_1000:
        sub_1100(rcx);
        return;
    }
    if (sub_2000(rdx) != 0) goto L_1000;
    return;";
    assert_eq!(left(body), now);
}

/// Without the wrapper a line is short enough to stand twice, one level
/// further in: the text of the whole pass is then the one with the wrapper.
#[test]
fn what_the_ends_make_longer_stays() {
    let body = "    uint64_t v1;
    uint64_t v2;
    do {
        if (rdx != 0) {
            if (rcx != 0) {
                v1 = rdx >> 16;
                if (*(uint32_t*)(rcx + 8) != v1) goto L_1000;
                v2 = *(uint32_t*)(rdx + 32);
                if (*(uint64_t*)rcx == 0 || (v2 & 2) == 0) break;
                sub_1100(rcx);
                sub_1200(rcx);
                sub_1300(rcx);
                sub_1400(rcx);
                return;
            }
            v1 = rdx;
        L_1000:
            v2 = *(uint32_t*)(rdx + 32);
        } else {
            v2 = *(uint32_t*)(rdx + 64);
            v1 = rdx;
        }
    } while (0);
    if ((v2 & 1) != 0) sub_2000(v1);";
    let old = lines(body);
    let mut new = old.clone();
    crate::decompile::equal_ends::apply_alike(&mut new, &Bools::default());
    let level = |line: &String| line.len() - line.trim_start().len();
    assert!(new.len() <= old.len(), "{}", new.join("\n"));
    assert!(new.iter().map(level).max() <= old.iter().map(level).max());
}
