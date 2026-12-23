//! The readable view without the compiler's own stores (`private_stores`).

use super::SourceLine;
use super::private_stores::{FrameStore, leave_out};

fn save(register: &str, offset: i64) -> Option<FrameStore> {
    Some(FrameStore::SavedRegister {
        register: register.to_owned(),
        offset,
        store: 0x1000,
    })
}

/// The view of `text` and its private slots, where a line that ends with
/// `// save REG` is the save of that register and one with `// state` the
/// exception state and `// parked` a value kept for want of a register, all 8
/// bytes below the entry stack pointer. The unwind
/// data names every save but those of R12.
fn view(text: &str) -> (String, Vec<i64>) {
    let stored: Vec<SourceLine> = text
        .lines()
        .map(|line| {
            let (text, frame_store) = match line.split_once(" // save ") {
                Some((text, register)) => (text, save(register, -8)),
                None => match line.split_once(" // ") {
                    Some((text, "state")) => {
                        (text, Some(FrameStore::ExceptionState { offset: -8 }))
                    }
                    Some((text, "parked")) => (text, Some(FrameStore::Parked { offset: -8 })),
                    _ => (line, None),
                },
            };
            SourceLine {
                frame_store,
                ..serde_json::from_value(serde_json::json!({"text": text, "source": null})).unwrap()
            }
        })
        .collect();
    let shown = stored.iter().map(|line| Some(line.text.clone())).collect();
    let saved = |store: u64, register: &str, offset: i64| {
        (store, offset) == (0x1000, -8) && register != "r12"
    };
    let view = leave_out(&stored, shown, &saved);
    (view.lines.join("\n"), view.slots)
}

const REACH: &str = "as the unwind data names these stores and assuming each call reaches only the objects it is handed and an access \
                     through a computed stack address stays in the object it starts from";

#[test]
fn a_save_is_named_in_the_header_and_not_printed() {
    let (text, slots) = view(
        "// assumes: a; rbx, r15 read as the caller left them; no parameter carries them; b\n\
         void f(uint64_t rdi) {\n    \
             uint64_t local_8, local_10;\n    \
             local_8 = rbx; // save rbx\n    \
             local_10 = r15;\n    \
             g(&local_10);\n\
         }",
    );
    assert_eq!(
        text,
        format!(
            "// assumes: a; r15 read as the caller left it; no parameter carries it; b; saves of \
             rbx not shown, {REACH}\n\
             void f(uint64_t rdi) {{\n    \
                 uint64_t local_10;\n    \
                 local_10 = r15;\n    \
                 g(&local_10);\n\
             }}"
        )
    );
    assert_eq!(slots, [-8]);
}

/// A text with no header gets one, before the function it speaks of, and a
/// clause of registers no line left reads goes.
#[test]
fn a_header_is_made_and_a_stale_clause_dropped() {
    let (text, _) = view("void f() {\n    *(uint64_t*)(rsp - 8) = 0xfffffffffffffffe; // state\n}");
    assert_eq!(
        text,
        "// assumes: the store of -2 at rsp - 0x8 not shown: the exception state, which only \
         __CxxFrameHandler3 reads\nvoid f() {\n}"
    );
    let (text, _) = view(
        "// assumes: rbx read as the caller left it; no parameter carries it\n\
         void f() {\n    *(uint64_t*)(rsp - 8) = rbx; // save rbx\n}",
    );
    assert_eq!(
        text,
        format!("// assumes: saves of rbx not shown, {REACH}\nvoid f() {{\n}}")
    );
}

/// A line that names a slot something else on the page names stays, and so
/// does one that holds more than the store; nothing is claimed of either.
#[test]
fn a_slot_named_elsewhere_or_a_line_with_more_stays() {
    for text in [
        "void f() {\n    uint64_t local_8;\n    local_8 = rbx; // save rbx\n    g(&local_8);\n}",
        "void f() {\n    if (c) *(uint64_t*)(rsp - 8) = rbx; // save rbx\n}",
        "void f() {\n    local_10 = local_8 = rbx; // save rbx\n}",
        "void f() {\n    *(uint64_t*)(rsp - 8) = g(rbx); // save rbx\n}",
        "void f() {\n    g(rbx); // save rbx\n}",
    ] {
        let (shown, slots) = view(text);
        assert_eq!(shown, text.replace(" // save rbx", ""));
        assert!(slots.is_empty());
    }
}

/// The members of a local's structure that only saves name go with them,
/// those another line names stay.
#[test]
fn a_structure_loses_the_members_only_saves_name() {
    let text = |tail: &str| {
        format!(
            "struct s {{\n    uint8_t field_0;\n    uint8_t pad_1[7];\n    uint64_t field_8;\n    \
             uint64_t field_10;\n}};\nvoid f() {{\n    struct s local_20;\n    \
             local_20.field_10 = rbp; // save rbp\n    local_20.field_8 = rbx; // save rbx\n    \
             g(&local_20);\n{tail}}}"
        )
    };
    let (shown, _) = view(&text(""));
    assert!(
        shown.starts_with("struct s {\n    uint8_t field_0;\n    uint8_t pad_1[7];\n};\n"),
        "{shown}"
    );
    let (shown, _) = view(&text("    h(local_20.field_10);\n"));
    assert!(shown.contains("    uint64_t field_10;\n};"), "{shown}");
    let (shown, _) = view(&text("    struct s *v1 = x;\n"));
    assert!(shown.contains("    uint64_t field_10;\n};"), "{shown}");
}

/// `long a[4]; a[1] = g; ... g = a[1];` with `register long g asm("r12")`:
/// the program's own store, which no unwind data names.
#[test]
fn a_store_the_unwind_data_does_not_name_stays() {
    let (text, slots) = view(
        "// assumes: rbx, r12 read as the caller left them; no parameter carries them\n\
         void f() {\n    \
             local_8 = r12; // save r12\n    \
             local_10 = rbx; // save rbx\n\
         }",
    );
    assert_eq!(slots, [-8]);
    assert!(text.contains("    local_8 = r12;\n}"), "{text}");
    assert!(
        text.starts_with(&format!(
            "// assumes: r12 read as the caller left it; no parameter carries it; saves of rbx \
             not shown, {REACH}\n"
        )),
        "{text}"
    );
}

/// A slot two values were parked in is one variable, which goes with both
/// stores; one the text still reads keeps them.
#[test]
fn stores_of_parked_values_go_with_their_variable() {
    let (text, slots) = view(
        "void f(uint64_t rdi) {\n    \
             float local_8, local_10;\n    \
             local_8 = v1; // parked\n    \
             g(v1);\n    \
             local_8 = v2; // parked\n    \
             local_10 = v2; // parked\n    \
             h(local_10);\n    \
             frame.slot_20 = v2; // parked\n    \
             frame.slot_24 = i(v2); // parked\n\
         }",
    );
    assert_eq!(
        text,
        "// assumes: stores of values the function keeps in stack slots, which the text names \
         where it loads them back, not shown, assuming each call reaches only the objects it is \
         handed\n\
         void f(uint64_t rdi) {\n    \
             float local_10;\n    \
             g(v1);\n    \
             local_10 = v2;\n    \
             h(local_10);\n    \
             frame.slot_24 = i(v2);\n\
         }"
    );
    assert_eq!(slots, [-8, -8]);
}
