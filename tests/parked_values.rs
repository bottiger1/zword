//! Values a compiler keeps in the frame for want of a register print as the
//! values, and slots that something else may write keep their loads, on
//! `tests/fixtures/parked_values`. What the texts compute is checked on
//! `tests/fixtures/difftest/parked.c` (`tests/differential.rs`).

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGES: [&str; 4] = ["gcc_o2.so", "gcc_o0.so", "msvc_o2.dll", "msvc_od.dll"];

fn text(store: &std::path::Path, image: &str, function: &str, more: &[&str]) -> String {
    let image = format!("parked_values/{image}");
    exports::body(&exports::decompile(store, &image, function, more))
}

/// The statements of the function's own routine.
fn statements(text: &str) -> Vec<&str> {
    text.lines()
        .skip_while(|line| !(line.contains('(') && line.ends_with('{') && !line.starts_with("//")))
        .skip(1)
        .take_while(|line| *line != "}")
        .collect()
}

fn names_stack(line: &str) -> bool {
    ["local_", "home_", "slot_", "rsp"]
        .iter()
        .any(|name| line.contains(name))
}

/// Eighteen floats read before nine are written: the compilers keep some in
/// the frame, the source has no variable there.
#[test]
fn a_parked_number_is_the_number() {
    let store = fixtures::Scratch::new("parked_numbers");
    for (image, more) in [
        ("gcc_o2.so", &[][..]),
        ("msvc_o2.dll", &[][..]),
        ("msvc_o2.dll", &["--readable"][..]),
        ("msvc_od.dll", &["--readable"][..]),
    ] {
        let text = text(&store.0, image, "product", more);
        let body = statements(&text);
        assert!(
            !body.iter().any(|line| names_stack(line)),
            "{image}:\n{text}"
        );
        // Each of the nine inputs of both is read at most once.
        for input in ["rdx[", "rsi["] {
            let reads = body
                .iter()
                .map(|line| line.matches(input).count())
                .sum::<usize>();
            assert!(reads <= 9, "{image}: {reads}\n{text}");
        }
    }
}

/// Whether the function returns the slot as it is after the last line with one
/// of `last_write`; `None` without such a line.
fn read_again(body: &[&str], last_write: &[&str]) -> Option<bool> {
    let at = body.iter().rposition(|line| {
        last_write.iter().any(|write| line.contains(write)) && !line.contains("return")
    })?;
    Some(
        body[at + 1..]
            .iter()
            .any(|line| line.contains("return") && (names_stack(line) || line.contains("frame."))),
    )
}

/// `body` without what its last line that `reads` does.
fn without<'t>(body: &[&'t str], reads: impl Fn(&str) -> bool) -> Vec<&'t str> {
    let at = body.iter().rposition(|line| reads(line)).unwrap();
    let mut body = body.to_vec();
    body[at] = "    return 0;";
    body
}

/// What a callee, an indexed store, another path or a store of a part wrote
/// into the slot is what the function returns, so its text reads the slot
/// after that.
#[test]
fn a_slot_something_else_may_write_is_read_again() {
    let store = fixtures::Scratch::new("parked_misses");
    for image in IMAGES {
        for (function, last_write) in [
            ("changed_by_callee", &["(*"][..]),
            ("changed_below", &["(*"]),
            // An address, or an element of the array.
            ("changed_by_index", &[" & 3) * 4", " & 3] = "]),
            ("changed_on_a_path", &[" > 3) "]),
            ("changed_in_part", &[" + 1) = "]),
        ] {
            let text = text(&store.0, image, function, &["--readable"]);
            let body = statements(&text);
            let again = read_again(&body, last_write)
                .unwrap_or_else(|| panic!("{image} {function}: no {last_write:?}\n{text}"));
            assert!(
                again,
                "{image} {function}: the slot is not read again\n{text}"
            );
            let known = without(&body, |line| line.contains("return"));
            assert_ne!(read_again(&known, last_write), Some(true), "{known:?}");
        }
    }
}

/// An object of eight bytes in the home space, reached by an index: a load
/// after the indexed store reads the slot again, and the store an indexed load
/// may read stays. The index is `k & 1` or `k & 7`, so every byte of the object
/// can be the one.
#[test]
fn an_object_in_the_home_space_is_reached_by_an_index() {
    let store = fixtures::Scratch::new("parked_home_objects");
    let slot = |line: &str| names_stack(line) || line.contains("frame");
    let stores = |line: &str| line.split_once(" = ").is_some_and(|(to, _)| slot(to));
    // The indexed access, as an address or an element, and whether the object
    // is read after it, or stored before it.
    let around = |body: &[&str], index: &[&str], written: bool| {
        let through = |line: &str| index.iter().any(|index| line.contains(index));
        let at = body.iter().position(|line| through(line) && slot(line))?;
        let whole = |line: &&str| slot(line) && !through(line);
        Some(if written {
            body[at + 1..].iter().any(whole)
        } else {
            body[..at].iter().any(|line| whole(line) && stores(line))
        })
    };
    for image in ["msvc_o2.dll", "msvc_od.dll"] {
        for more in [&[][..], &["--readable"][..]] {
            for (function, index) in [
                ("pair_written_by_index", [" & 1)", " & 1]"]),
                ("pair_read_by_index", [" & 7)", " & 7]"]),
            ] {
                let text = text(&store.0, image, function, more);
                let body = statements(&text);
                let written = function == "pair_written_by_index";
                let kept = around(&body, &index, written)
                    .unwrap_or_else(|| panic!("{image} {function}: no indexed access\n{text}"));
                assert!(
                    kept,
                    "{image} {function}: not read after the store, or not stored before the load\n{text}"
                );
                // Without the read, or the stores, it fails.
                let through = |line: &str| index.iter().any(|index| line.contains(index));
                let at = body
                    .iter()
                    .position(|line| through(line) && slot(line))
                    .unwrap();
                let mut lost = body.clone();
                for line in if written {
                    &mut lost[at + 1..]
                } else {
                    &mut lost[..at]
                } {
                    if written && slot(line) || stores(line) {
                        *line = "    return 0;";
                    }
                }
                assert_ne!(around(&lost, &index, written), Some(true), "{lost:?}");
            }
        }
    }
}

/// `setjmp` returns again after the variable was changed, and a handler runs
/// after the guarded code changed it: both stores stay, and what is returned
/// is the variable.
#[test]
fn a_slot_read_after_a_jump_back_keeps_its_stores() {
    let store = fixtures::Scratch::new("parked_jumps");
    for (image, function) in [
        ("gcc_o2.so", "changed_before_longjmp"),
        ("gcc_o0.so", "changed_before_longjmp"),
        ("msvc_o2.dll", "changed_before_longjmp"),
        ("msvc_od.dll", "changed_before_longjmp"),
        ("msvc_o2.dll", "read_by_handler"),
        ("msvc_od.dll", "read_by_handler"),
    ] {
        let text = text(&store.0, image, function, &["--readable"]);
        let body = statements(&text);
        let slot = body
            .iter()
            .filter_map(|line| line.trim().split_once(" = "))
            .find(|(slot, value)| names_stack(slot) && value.ends_with(" * 3;"))
            .unwrap_or_else(|| panic!("{image} {function}: no first store\n{text}"))
            .0;
        assert!(
            body.iter()
                .filter(|line| line.contains(&format!("{slot} = ")))
                .count()
                >= 2,
            "{image} {function}: a store is missing\n{text}"
        );
        assert!(
            body.iter()
                .any(|line| line.contains("return") && line.contains(slot)),
            "{image} {function}: {slot} is not returned\n{text}"
        );
    }
}

/// The saves of preserved registers beside an array the function indexes: the
/// source has no such stores.
#[test]
fn saves_beside_an_indexed_array_are_not_shown() {
    let store = fixtures::Scratch::new("parked_saves");
    let both = ["rbx", "rbp", "r12", "r13", "r14", "r15"];
    let microsoft = [&both[..], &["rsi", "rdi"]].concat();
    for (image, saved) in [("gcc_o2.so", &both[..]), ("msvc_o2.dll", &microsoft[..])] {
        let text = text(&store.0, image, "saved_beside_array", &["--readable"]);
        for line in statements(&text) {
            let register = line
                .trim()
                .strip_suffix(';')
                .and_then(|line| line.split_once(" = "))
                .map(|(_, value)| value);
            assert!(
                !register.is_some_and(|register| saved.contains(&register)),
                "{image}: {line}\n{text}"
            );
        }
        assert!(text.contains("saves of "), "{image}\n{text}");
    }
}

/// `int head[4]` above a computed allocation is an object of the frame, and
/// the allocation is still taken off the stack pointer.
#[test]
fn an_object_above_a_computed_allocation_has_a_name() {
    let store = fixtures::Scratch::new("parked_alloca");
    for image in ["gcc_o2.so", "msvc_o2.dll", "msvc_od.dll"] {
        let text = text(&store.0, image, "allocated", &["--readable"]);
        let body = statements(&text);
        assert!(
            body.iter().any(|line| line.contains("(&frame.obj_")),
            "{image}: head is not named\n{text}"
        );
        assert!(
            body.iter()
                .any(|line| line.contains("rsp - ") && line.contains(" - ")),
            "{image}: no allocation\n{text}"
        );
    }
}

/// The seventh argument is on the stack, and a `pop` after the call only gives
/// the stack back: the call shows it.
#[test]
fn an_argument_popped_after_the_call_is_the_calls() {
    let store = fixtures::Scratch::new("parked_argument");
    for image in IMAGES {
        let text = text(&store.0, image, "pops_argument", &[]);
        let call = statements(&text)
            .into_iter()
            .find(|line| line.contains("seven("))
            .unwrap_or_else(|| panic!("{image}\n{text}"));
        assert!(!call.contains('?'), "{image}: {call}\n{text}");
        assert_eq!(call.matches(", ").count(), 6, "{image}: {call}\n{text}");
    }
}

/// A pointer into an array is kept where the code does not name the place it
/// is read back from: by a callee that got it on the stack, in the upper half
/// of a wide copy, in a structure copied by `rep movsb`. A store below it then
/// writes the element before, which is below every address the code names. The
/// source reads that element after the store, and in `before` ahead of it.
#[test]
fn a_store_below_a_pointer_kept_unseen_writes_the_element_there() {
    let store = fixtures::Scratch::new("parked_kept");
    for (image, function, again) in [
        ("kept_o0.so", "argument", true),
        ("kept_o0.so", "before", false),
        ("kept_od.dll", "half", true),
        ("kept_od.dll", "copied", true),
    ] {
        let text = text(&store.0, image, function, &[]);
        let body = statements(&text);
        let through = |line: &&str| line.contains(" - 4) = ") || line.starts_with("    *v1 = ");
        let at = body.iter().rposition(through);
        let at = at.unwrap_or_else(|| panic!("no store in {function}:\n{text}"));
        let line = *body.last().unwrap();
        assert!(line.contains("return "), "{function}:\n{text}");
        assert_eq!(names_stack(line), again, "{function}:\n{text}");
        // As a variable of its own the element is not where the store goes.
        assert!(!line.contains("local_"), "{function}:\n{text}");
        if !again {
            let read = |line: &&str| line.contains(" v2 = ") && names_stack(line);
            assert!(body[..at].iter().any(read), "{function}:\n{text}");
        }
    }
}

/// The pointer is moved down before the store, once, twice, in a loop, by a
/// variable amount or in a vector: unoptimised code keeps the new pointer in
/// a slot, and the store has no constant offset. The source returns the elements the store wrote.
#[test]
fn a_store_through_a_kept_pointer_moved_down_writes_the_element_there() {
    let store = fixtures::Scratch::new("parked_moved");
    for image in ["kept_o0.so", "kept_od.dll"] {
        for (function, elements) in [
            ("stepped", 1),
            ("twice", 2),
            ("walked", 2),
            ("back", 2),
            ("paired", 2),
        ] {
            for more in [&[][..], &["--readable"][..]] {
                let text = text(&store.0, image, function, more);
                let body = statements(&text);
                let store = body
                    .iter()
                    .rposition(|line| line.contains("*)(") && line.contains(") = "))
                    .unwrap_or(0);
                let after = body[store + 1..].join("\n");
                let read: usize = ["frame.", "rsp - "]
                    .iter()
                    .map(|name| after.matches(name).count())
                    .sum();
                assert!(read >= elements, "{image} {function}:\n{text}");
                let last = body.last().unwrap();
                assert!(!last.contains("local_"), "{image} {function}:\n{text}");
            }
        }
    }
}

/// A thread that was given the address of a member goes back to the object and
/// writes it while the function waits, in a loop or by one look at the state
/// (`waits.cpp`). No call is between the member's store and its load, and the
/// text loads the member all the same, after the store that lets the thread
/// write. The wait reads `state` in the frame too, but for `flagged`, which
/// waits for a global.
#[test]
fn a_member_another_thread_may_write_is_read_after_the_wait() {
    let store = fixtures::Scratch::new("parked_waits");
    for image in ["waits_gcc.so", "waits_msvc.dll"] {
        for (function, ready, reads) in [
            ("queued", " = 3;", 1 + 2),
            ("rounds", " = 1;", 1 + 1),
            ("flagged", " = 1;", 2),
            ("asked", " = 1;", 1 + 1),
        ] {
            for more in [&[][..], &["--readable"][..]] {
                let text = text(&store.0, image, function, more);
                let body = statements(&text);
                let at = body
                    .iter()
                    .rposition(|line| line.ends_with(ready))
                    .unwrap_or_else(|| panic!("{image} {function}: no {ready}\n{text}"));
                let after = body[at + 1..].join("\n");
                let found: usize = ["frame.", "rsp - "]
                    .iter()
                    .map(|name| after.matches(name).count())
                    .sum();
                assert!(
                    found >= reads,
                    "{image} {function}: {found} of {reads}\n{text}"
                );
                // As a variable of its own the member is not what the thread
                // writes.
                assert!(!text.contains("local_"), "{image} {function}:\n{text}");
            }
        }
        // No address of the frame is given away: the values stay values.
        let text = text(&store.0, image, "crowded", &[]);
        assert!(
            !statements(&text).iter().any(|line| names_stack(line)),
            "{image}:\n{text}"
        );
    }
}

/// The address is chosen by a branch, a conditional move or an index, has a
/// constant added after the choice, or is half of a vector: given away like a
/// constant one. The source reads `first`, `second` and `last` of each object
/// after the wait.
#[test]
fn a_member_of_a_chosen_object_is_read_after_the_wait() {
    let store = fixtures::Scratch::new("parked_chosen");
    for image in [
        "chosen_o1.so",
        "chosen_o2.so",
        "chosen_o3.so",
        "chosen_os.so",
        "chosen_msvc_o1.dll",
        "chosen_msvc_o2.dll",
    ] {
        for (function, reads) in [
            ("joined", 6),
            ("offered", 3),
            ("picked", 6),
            ("stepped", 6),
            ("indexed", 6),
            ("halves", 6),
        ] {
            for more in [&[][..], &["--readable"][..]] {
                let text = text(&store.0, image, function, more);
                let body = statements(&text);
                let wait = body
                    .iter()
                    .rposition(|line| line.contains("while"))
                    .unwrap_or_else(|| panic!("{image} {function}: no wait\n{text}"));
                let after = body[wait + 1..].join("\n");
                let found: usize = ["frame.", "rsp - "]
                    .iter()
                    .map(|name| after.matches(name).count())
                    .sum();
                assert!(
                    found >= reads,
                    "{image} {function}: {found} of {reads}\n{text}"
                );
                assert!(!text.contains("local_"), "{image} {function}:\n{text}");
            }
        }
    }
}
