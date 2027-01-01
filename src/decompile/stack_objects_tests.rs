//! The `--readable` guess for a function's stack frame (`stack_objects`).

use super::guesses::{Candidate, Guesses, apply_framed_with};
use super::stack_floor::StackFacts;

/// The readable text of a function whose lowest stack pointer is the
/// entry one (a leaf).
fn readable(text: &str) -> (String, Guesses) {
    framed(text, Some(0))
}

fn framed(text: &str, lowest_stack_pointer: Option<i64>) -> (String, Guesses) {
    let mut shown: Vec<String> = text.lines().map(str::to_owned).collect();
    let facts = lowest_stack_pointer.map(|lowest| StackFacts {
        entered_by_call: true,
        lowest,
        ..StackFacts::default()
    });
    let guesses = apply_framed_with(
        &mut shown,
        true,
        &Guesses::default(),
        facts.as_ref(),
        None,
        &[],
    );
    (shown.join("\n"), guesses)
}

#[test]
fn an_object_passed_by_address_is_a_member_of_one_frame_structure() {
    let (text, guesses) = readable(
        "void f(uint64_t *rcx, uint64_t rdx) {\n\
         \x20   if (*rcx != 2) {\n\
         \x20       *(uint64_t*)(rsp - 0x20) = rdx;\n\
         \x20       *(uint64_t*)(rsp - 0x28) = (uint64_t)&g_1000;\n\
         \x20       *(uint8_t*)(rsp - 0x18) = 0;\n\
         \x20       g(rcx, rsp - 0x28) /* arguments inferred */;\n\
         \x20       h(rsp - 0x28);\n\
         \x20   }\n\
         }",
    );
    assert_eq!(
        text,
        "struct obj_28 {\n\
         \x20   uint64_t f_0;\n\
         \x20   uint64_t f_8;\n\
         \x20   uint8_t f_10;\n\
         } __attribute__((packed));\n\
         struct frame_f {\n\
         \x20   struct obj_28 obj_28;\n\
         \x20   uint8_t pad_11[0x17];\n\
         } __attribute__((packed));\n\
         // guesses: 1 marked /*~*/ (stack frame 1)\n\
         void f(uint64_t *rcx, uint64_t rdx) {\n\
         \x20   struct frame_f frame __attribute__((aligned(16))) /*~*/; /*~ 0x28 bytes from rsp - 0x28 */\n\
         \x20   if (*rcx != 2) {\n\
         \x20       frame.obj_28.f_8 = rdx;\n\
         \x20       frame.obj_28.f_0 = (uint64_t)&g_1000;\n\
         \x20       frame.obj_28.f_10 = 0;\n\
         \x20       g(rcx, &frame.obj_28) /* arguments inferred */;\n\
         \x20       h(&frame.obj_28);\n\
         \x20   }\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::StackFrame), 1);
}

/// The note of what else a call may pass is no part of its last argument: the
/// object handed there keeps its name.
#[test]
fn an_object_before_a_note_of_possible_arguments_is_named() {
    let body = |call: &str| {
        readable(&format!(
            "uint64_t f(uint64_t rdi, uint64_t rcx) {{\n\
             \x20   {call};\n\
             \x20   return *(uint64_t*)(rsp - 0x20);\n\
             }}"
        ))
        .0
    };
    let plain = body("g(rdi, rsp - 0x28)");
    assert!(plain.contains("g(rdi, &frame.obj_28);"), "{plain}");
    for note in ["/* rdx, r8=rcx? */", "/* rdx=rcx + 0x10, r8? */"] {
        let noted = body(&format!("g(rdi, rsp - 0x28 {note})"));
        assert_eq!(noted.replace(&format!(" {note}"), ""), plain);
    }
}

/// A variable index off the frame pointer (clang keeps `rbp` = entry
/// RSP - 8) reaches another object's bytes: one frame holds both, so the
/// write and the read name the same storage.
#[test]
fn arithmetic_on_a_frame_address_stays_inside_the_frame() {
    let (text, _) = readable(
        "uint64_t f(uint64_t rdi) {\n\
         \x20   *(uint64_t*)(rsp - 8) = rbp;\n\
         \x20   *(uint32_t*)(rsp - 0x28) = 1;\n\
         \x20   *(uint32_t*)(rsp - 8 + (rdi % 6) * 4 - 0x20) = 9;\n\
         \x20   return *(uint32_t*)(rsp - 0x28);\n\
         }",
    );
    for line in [
        "    uint32_t slot_28;\n",
        "    uint64_t slot_8;\n",
        "    frame.slot_8 = rbp;\n",
        "    *(uint32_t*)((uint64_t)&frame.slot_28 + (rdi % 6) * 4) = 9;\n",
        "    return frame.slot_28;\n",
        "/*~ 0x28 bytes from rsp - 0x28 */",
    ] {
        assert!(text.contains(line), "{text}");
    }
    assert!(!text.contains("obj_"), "{text}");
    assert!(!text.contains("(rsp"), "{text}");
}

/// A pointer kept in a slot and stepped below the object it was set to
/// (`rp_walk_down`): the bytes it reaches are frame members too.
#[test]
fn a_kept_pointer_reaches_bytes_of_the_same_frame() {
    let (text, _) = readable(
        "uint64_t f() {\n\
         \x20   *(uint32_t*)(rsp - 0x28) = 1;\n\
         \x20   *(uint32_t*)(rsp - 0x38) = 2;\n\
         \x20   *(uint64_t*)(rsp - 0x40) = rsp - 0x28;\n\
         \x20   *(uint32_t*)(*(uint64_t*)(rsp - 0x40) - 0x10) = 7;\n\
         \x20   return *(uint32_t*)(rsp - 0x38);\n\
         }",
    );
    for line in [
        "    frame.slot_40 = (uint64_t)&frame.obj_28;\n",
        "    *(uint32_t*)(frame.slot_40 - 0x10) = 7;\n",
        "    return frame.slot_38;\n",
    ] {
        assert!(text.contains(line), "{text}");
    }
}

/// `rp_pass_mid` at -O0: `a[4]` is given to a callee that writes `p[-1]`,
/// `a[3]`, which the function reads back. Whatever the callee touches, it
/// is a byte of the frame the function reads through the same structure.
#[test]
fn bytes_a_callee_writes_below_its_pointer_are_read_through_the_frame() {
    let (text, _) = readable(
        "uint64_t rp_pass_mid(uint32_t rdi) {\n\
         \x20   *(uint32_t*)(rsp - 0xc) = rdi;\n\
         \x20   *(uint32_t*)(rsp - 0x2c) = *(uint32_t*)(rsp - 0xc);\n\
         \x20   *(uint32_t*)(rsp - 0x28) = 1;\n\
         \x20   rp_clear_prev(rsp - 0x28);\n\
         \x20   return *(uint32_t*)(rsp - 0x2c) + *(uint32_t*)(rsp - 0x28);\n\
         }",
    );
    for line in [
        "struct frame_rp_pass_mid {\n",
        "    rp_clear_prev(&frame.obj_28);\n",
        "    return frame.slot_2c + frame.obj_28.f_0;\n",
        "    frame.slot_c = rdi;\n",
        "/*~ 0x38 bytes from rsp - 0x38 */",
    ] {
        assert!(text.contains(line), "{text}");
    }
}

/// The bytes of overlapping accesses are one member of the widest one's
/// type; the narrower access is a cast into it.
#[test]
fn accesses_of_several_widths_at_once_share_a_member() {
    let (text, _) = readable(
        "uint64_t f() {\n\
         \x20   g(rsp - 0x28);\n\
         \x20   return *(uint64_t*)(rsp - 0x28) + *(uint32_t*)(rsp - 0x24);\n\
         }",
    );
    assert!(
        text.contains("return frame.obj_28.f_0 + *(uint32_t*)((uint8_t*)&frame.obj_28.f_0 + 4);"),
        "{text}"
    );
    assert!(text.contains("    g(&frame.obj_28);\n"), "{text}");
}

/// Four floats copied at once are an array of them: the copies go through its
/// address.
#[test]
fn floats_moved_sixteen_bytes_at_a_time_are_an_array() {
    let (text, _) = readable(
        "void f(float *rcx) {\n\
         \x20   *(uint128_t*)(rsp - 0x20) = *(uint128_t*)rcx;\n\
         \x20   *(float*)(rsp - 0x1c) = *(float*)(rsp - 0x18) * 2.0f;\n\
         \x20   *(uint128_t*)(rsp - 0x40) = 0;\n\
         \x20   *(uint32_t*)(rsp - 0x40) = 3;\n\
         \x20   g(rsp - 0x20, rsp - 0x40);\n\
         }",
    );
    for line in [
        "    float f_0[4];",
        "    *(uint128_t*)frame.obj_20.f_0 = *(uint128_t*)rcx;",
        "    frame.obj_20.f_0[1] = frame.obj_20.f_0[2] * 2.0f;",
        // One word of the other is an integer.
        "    uint128_t f_0;",
        "    frame.obj_40.f_0 = 0;",
        "    *(uint32_t*)&frame.obj_40.f_0 = 3;",
    ] {
        assert!(text.contains(line), "{line:?} in {text}");
    }
}

#[test]
fn any_other_use_of_the_stack_pointer_is_its_address_in_the_frame() {
    let (text, _) = readable(
        "uint64_t f(uint64_t rax) {\n\
         \x20   uint64_t v1 = rsp;\n\
         \x20   g(rsp - 0x18);\n\
         \x20   return rax - rsp - 0x18 + v1;\n\
         }",
    );
    assert!(
        text.contains("uint64_t v1 = ((uint64_t)&frame + 0x18);"),
        "{text}"
    );
    assert!(
        text.contains("return rax - ((uint64_t)&frame + 0x18) - 0x18 + v1;"),
        "{text}"
    );
}

/// What the printer writes above the routine of a landing pad.
fn pad(note: &str, routine: &str) -> String {
    format!(
        "\n// landing pad 0x19ca (cleanup): code of this function that only an exception reaches\n\
         // inferred: registers it reads before writing hold what the code before it left, shown by their names; {note}\n\
         {routine}"
    )
}

const SAME: &str = "rsp is this function's entry stack pointer, as above";

const GUARDED: &str = "uint64_t f(uint64_t rdi) {\n\
    \x20   *(uint64_t*)(rsp - 0x40) = rdi;\n\
    \x20   Box::Box(rsp - 0x38, rdi);\n\
    \x20   uint64_t v1 = may(rdi + *(uint32_t*)(rsp - 0x34));\n\
    \x20   Box::~Box(rsp - 0x38);\n\
    \x20   return v1;\n\
    }";

fn with_pad(body: &str, pad: &str) -> String {
    let (text, _) = framed(&format!("{body}{pad}"), Some(-0x48));
    text
}

/// `Box` has its constructor and destructor called on `rsp - 0x38`, the
/// cleanup runs on the same object: one structure says so, and every byte
/// keeps its distance from `rsp` in both routines.
#[test]
fn a_landing_pad_names_the_same_frame() {
    let routine = "void landing_pad_19ca() {\n\
        \x20   *(uint8_t*)(rsp - 0x34) = 1;\n\
        \x20   *(uint32_t*)(rsp - 0x30) = 5;\n\
        \x20   Box::~Box(rsp - 0x38);\n\
        \x20   __continue_in_body(0x1240); // rbx = *(uint64_t*)(rsp - 0x40), rcx = rsp - 0x38\n\
        }";
    let text = with_pad(GUARDED, &pad(SAME, routine));
    for line in [
        "struct obj_38 {\n    uint8_t pad_0[4];\n    uint32_t f_4;\n    uint32_t f_8;\n}",
        "struct frame_f {\n    uint8_t pad_0[8];\n    uint64_t slot_40;\n    struct obj_38 obj_38;\n    uint8_t pad_1c[0x2c];\n}",
        "// guesses: 1 marked /*~*/ (stack frame 1)\n",
        "    struct frame_f frame __attribute__((aligned(16))) /*~*/; /*~ 0x48 bytes from rsp - 0x48 */\n",
        "    frame.slot_40 = rdi;\n    Box::Box(&frame.obj_38, rdi);\n",
        "may(rdi + frame.obj_38.f_4);\n    Box::~Box(&frame.obj_38);\n",
        "void landing_pad_19ca() {\n\
         \x20   struct frame_f &frame = *(struct frame_f *)(rsp - 0x48);\n\
         \x20   *(uint8_t*)&frame.obj_38.f_4 = 1;\n\
         \x20   frame.obj_38.f_8 = 5;\n\
         \x20   Box::~Box(&frame.obj_38);\n\
         \x20   __continue_in_body(0x1240); // rbx = frame.slot_40, rcx = (uint64_t)&frame.obj_38\n\
         }",
    ] {
        assert!(text.contains(line), "{line}\n---\n{text}");
    }
    assert_eq!(text.matches("rsp - ").count(), 2, "{text}");
}

/// A routine has the structures of its pointers declared above it.
#[test]
fn a_landing_pad_below_its_structures_names_the_frame() {
    let routine = "struct s_19ca_1 {\n\
        \x20   uint64_t field_0;\n\
        };\n\
        void landing_pad_19ca() {\n\
        \x20   struct s_19ca_1 *v1 = (struct s_19ca_1 *)*(uint64_t*)(rsp - 0x40);\n\
        \x20   v1->field_0 = 1;\n\
        \x20   Box::~Box(rsp - 0x38);\n\
        }";
    let text = with_pad(GUARDED, &pad(SAME, routine));
    for line in [
        "    frame.slot_40 = rdi;\n    Box::Box(&frame.obj_38, rdi);\n",
        "void landing_pad_19ca() {\n\
         \x20   struct frame_f &frame = *(struct frame_f *)(rsp - 0x48);\n\
         \x20   struct s_19ca_1 *v1 = (struct s_19ca_1 *)frame.slot_40;\n\
         \x20   v1->field_0 = 1;\n\
         \x20   Box::~Box(&frame.obj_38);\n\
         }",
    ] {
        assert!(text.contains(line), "{line}\n---\n{text}");
    }
}

/// The symbol table can name the code a pad starts with (`f_cold`).
#[test]
fn a_landing_pad_with_a_name_of_its_own_names_the_frame() {
    let routine = "void f_cold() {\n    Box::~Box(rsp - 0x38);\n}";
    let text = with_pad(GUARDED, &pad(SAME, routine));
    assert!(
        text.contains(
            "void f_cold() {\n\
             \x20   struct frame_f &frame = *(struct frame_f *)(rsp - 0x48);\n\
             \x20   Box::~Box(&frame.obj_38);\n}"
        ),
        "{text}"
    );
    assert_eq!(text.matches(" &frame = ").count(), 1, "{text}");
}

/// The object the only address is of would be a variable of the function;
/// a routine beside it needs the place in the frame.
#[test]
fn the_only_object_stays_in_the_frame_with_a_landing_pad() {
    let body = "void f(uint64_t rdi) {\n\
        \x20   Box::Box(rsp - 0x48, rdi);\n\
        \x20   Box::~Box(rsp - 0x48);\n\
        }";
    let routine = "void landing_pad_19ca() {\n    Box::~Box(rsp - 0x48);\n}";
    assert!(with_pad(body, "").contains("local_48"));
    let text = with_pad(body, &pad(SAME, routine));
    assert!(!text.contains("local_48"), "{text}");
    assert!(
        text.contains(
            "void landing_pad_19ca() {\n\
             \x20   struct frame_f &frame = *(struct frame_f *)(rsp - 0x48);\n\
             \x20   Box::~Box(&frame.obj_48);\n}"
        ),
        "{text}"
    );
}

/// Everything else that may run behind the function, or a frame that is not
/// known or not the function's alone, keeps the addresses.
#[test]
fn a_frame_not_shown_to_be_the_functions_keeps_its_addresses() {
    let cleanup = "void landing_pad_19ca() {\n    Box::~Box(rsp - 0x38);\n}";
    let kept = |body: &str, pad: &str| {
        let text = with_pad(body, pad);
        assert!(!text.contains("frame_f"), "{text}");
        assert!(text.contains("Box::Box(rsp - 0x38, rdi);"), "{text}");
    };
    assert!(with_pad(GUARDED, &pad(SAME, cleanup)).contains("frame_f"));
    // The routine's `rsp` is not said to be the function's.
    let slots = "frame slots are read through the registers that address the frame";
    kept(GUARDED, &pad(slots, cleanup));
    // Two routines, and only the first is said to be.
    let second = cleanup.replace("19ca", "19de");
    kept(
        GUARDED,
        &format!("{}{}", pad(SAME, cleanup), pad(slots, &second)),
    );
    // Not a landing pad.
    let other = cleanup.replace("landing_pad", "exception_continuation");
    kept(GUARDED, &pad(SAME, &other));
    for line in [
        // The return address, and an access that runs across it.
        "*(uint64_t*)rsp = 1;",
        "*(uint64_t*)(rsp + 8) = 1;",
        "*(uint64_t*)(rsp - 4) = 1;",
        // An index that may end above.
        "*(uint64_t*)(rsp - 0x20 + rbx * 8 + 0x28) = 1;",
        "rsp = rbx;",
        // The name is taken.
        "frame = 1;",
        "obj_38 = 1;",
    ] {
        let routine = cleanup.replace("() {\n", &format!("() {{\n    {line}\n"));
        kept(GUARDED, &pad(SAME, &routine));
    }
    // No frame of a known size.
    let (text, _) = framed(&format!("{GUARDED}{}", pad(SAME, cleanup)), None);
    assert!(!text.contains("frame_f"), "{text}");
    let mut shown: Vec<String> = format!("{GUARDED}{}", pad(SAME, cleanup))
        .lines()
        .map(str::to_owned)
        .collect();
    let facts = StackFacts {
        entered_by_call: true,
        lowest: -0x48,
        variable: [-0x48].into(),
        ..StackFacts::default()
    };
    apply_framed_with(
        &mut shown,
        true,
        &Guesses::default(),
        Some(&facts),
        None,
        &[],
    );
    assert!(!shown.join("\n").contains("frame_f"), "{shown:?}");
}

#[test]
fn a_frame_named_by_a_later_routine_keeps_the_default_text() {
    let source = "void f() {\n\
         \x20   Guard::Guard(rsp - 0x18);\n\
         \x20   Guard::~Guard(rsp - 0x18);\n\
         }\n\
         void landing_pad_19ca() {\n\
         \x20   Guard::~Guard(rsp - 0x18);\n\
         }";
    let (text, guesses) = readable(source);
    assert_eq!(text, source);
    assert_eq!(guesses.total(), 0);
}

/// Nothing but the function reaches bytes whose address it never makes.
#[test]
fn frame_bytes_only_accessed_are_variables() {
    let (text, guesses) = readable(
        "uint64_t f(uint64_t rdi) {\n\
         \x20   *(uint64_t*)(rsp - 0x10) = rdi;\n\
         \x20   g();\n\
         \x20   return *(uint64_t*)(rsp - 0x10);\n\
         }",
    );
    assert_eq!(
        text,
        "uint64_t f(uint64_t rdi) {\n\
         \x20   uint64_t local_10;\n\
         \x20   local_10 = rdi;\n\
         \x20   g();\n\
         \x20   return local_10;\n\
         }"
    );
    assert_eq!(guesses.total(), 0);
}

/// The caller's argument slots are not the function's frame: they are
/// variables beside it. The return address keeps its spelling.
#[test]
fn bytes_above_the_entry_stack_pointer_are_not_the_frame() {
    let (text, _) = readable(
        "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint64_t*)(rsp + 8) = rcx;\n\
         \x20   g(rsp - 0x18);\n\
         \x20   return *(uint64_t*)(rsp + 8) + *(uint64_t*)(rsp - 0x18);\n\
         }",
    );
    assert!(
        text.contains("    uint64_t stack_8;\n") && text.contains("    stack_8 = rcx;\n"),
        "{text}"
    );
    assert!(
        text.contains("    return stack_8 + frame.obj_18.f_0;\n"),
        "{text}"
    );
    let source = "uint64_t f() {\n\
         \x20   return *(uint64_t*)rsp;\n\
         }";
    assert!(!readable(source).0.contains("stack_"));
}

/// A use of the stack pointer itself beside the caller's bytes, or one
/// that writes it, would split one pointer between two objects.
#[test]
fn the_stack_pointer_itself_beside_caller_bytes_leaves_the_text_alone() {
    for source in [
        "uint64_t f(uint64_t rcx) {\n\
         \x20   uint64_t v1 = rsp;\n\
         \x20   g(rsp - 0x18);\n\
         \x20   return *(uint64_t*)(v1 + 8) + *(uint64_t*)(rsp + 8);\n\
         }",
        "uint64_t f(uint64_t rcx) {\n\
         \x20   g(rsp - 0x18);\n\
         \x20   rsp = rsp - rcx;\n\
         \x20   return *(uint64_t*)(rsp - 0x18);\n\
         }",
    ] {
        let short = source.replace("rsp = rsp - rcx;", "rsp -= rcx;");
        assert_eq!(readable(source).0, short);
    }
}

/// The constants added to a frame address in arithmetic say how far below
/// it the expression reaches: the frame covers those bytes too.
#[test]
fn the_frame_reaches_as_low_as_an_address_plus_its_constants() {
    let (text, _) = readable(
        "uint64_t f(uint64_t rdi) {\n\
         \x20   *(uint64_t*)(rsp - 8) = rbp;\n\
         \x20   *(uint32_t*)(rsp - 8 + (uint64_t)(rdi % 6) * 4 - 0x40) = 9;\n\
         \x20   return *(uint32_t*)(rsp - 0x18);\n\
         }",
    );
    assert!(text.contains("/*~ 0x48 bytes from rsp - 0x48 */"), "{text}");
    assert!(
        text.contains("*(uint32_t*)(((uint64_t)&frame + 0) + (uint64_t)(rdi % 6) * 4) = 9;"),
        "{text}"
    );
}

/// `sb_two_callees_below`: callees given `&a[4]` reach `a[0..3]`, bytes
/// the function never names. The frame reaches down to the lowest stack
/// pointer the function sets, so those bytes are the frame's too.
#[test]
fn the_frame_reaches_down_to_the_lowest_stack_pointer() {
    let source = "uint64_t f(uint32_t rdi) {\n\
         \x20   fill_around(rsp - 0x28);\n\
         \x20   *(uint32_t*)(rsp - 0x28) = rdi;\n\
         \x20   return sum_around(rsp - 0x28);\n\
         }";
    let (text, _) = framed(source, Some(-0x48));
    assert!(text.contains("/*~ 0x48 bytes from rsp - 0x48 */"), "{text}");
    assert!(
        text.contains("    uint8_t pad_0[0x20];\n    struct obj_28 obj_28;\n"),
        "{text}"
    );
    // A stack pointer not known exactly (a variable allocation) leaves the
    // text alone.
    let (text, guesses) = framed(source, None);
    assert_eq!(text, source);
    assert_eq!(guesses.total(), 0);
}

/// `sb_idx_only` without a frame pointer: the constants after an
/// `rsp + <expr>` use say how low it reaches.
#[test]
fn constants_after_a_stack_pointer_use_extend_the_frame() {
    let (text, _) = readable(
        "uint64_t f(uint64_t rdi) {\n\
         \x20   *(uint32_t*)(rsp - 4) = 0;\n\
         \x20   *(uint32_t*)(rsp + (uint64_t)rdi * 4 - 0x48) = 1;\n\
         \x20   return *(uint32_t*)(rsp - 4);\n\
         }",
    );
    assert!(text.contains("/*~ 0x48 bytes from rsp - 0x48 */"), "{text}");
    assert!(
        text.contains("*(uint32_t*)(((uint64_t)&frame + 0x48) + (uint64_t)rdi * 4 - 0x48) = 1;"),
        "{text}"
    );
}

/// MSVC puts an array of 8 bytes in a home slot and reads an element at the
/// stack pointer below the frame plus index and constant. The frame ends
/// below the return address, so it does not hold that byte.
#[test]
fn an_index_that_reaches_the_home_space_is_not_in_the_frame() {
    let source = "uint64_t f(uint32_t rcx) {\n\
         \x20   fill(rsp + 8, 8);\n\
         \x20   fill(rsp - 0x18, 0x10);\n\
         \x20   return *(uint8_t*)(rsp - 0x38 + (uint64_t)(rcx & 7) + 0x40);\n\
         }";
    let (text, guesses) = framed(source, Some(-0x38));
    assert_eq!(text, source);
    assert_eq!(guesses.total(), 0);
}

/// A comment beside an address is no part of the expression it stands in: a
/// marked argument is still a whole argument.
#[test]
fn a_comment_beside_an_argument_changes_nothing() {
    let source = "uint64_t f(uint64_t rcx) {\n\
         \x20   uint32_t v = *(uint32_t*)(rsp + 8);\n\
         \x20   fill(rcx, /*?*/ rsp - 0x18 /* r8=v? */);\n\
         \x20   return *(uint32_t*)(rsp - 0x18) + v;\n\
         }";
    let (text, _) = framed(source, Some(-0x38));
    assert!(
        text.contains("fill(rcx, /*?*/ &frame.obj_18 /* r8=v? */);"),
        "{text}"
    );
    assert!(text.contains("return frame.obj_18.f_0 + v;"), "{text}");
}

/// The address a computed allocation is taken off stays as it is, and the
/// objects of the frame above it are named.
#[test]
fn a_computed_allocation_is_no_part_of_the_frame() {
    let mut lines: Vec<String> = "uint64_t f(uint64_t rcx) {\n\
         \x20   fill(rsp - 0x20);\n\
         \x20   uint64_t v = rsp - 0x48 - (rcx & 0xfffffffffffffff0) + 0x20;\n\
         \x20   use(v, rsp - 0x20);\n\
         \x20   return *(uint64_t*)(rsp - 0x20);\n\
         }"
    .lines()
    .map(str::to_owned)
    .collect();
    let facts = super::stack_floor::StackFacts {
        lowest: -0x48,
        variable: [-0x48].into(),
        ..Default::default()
    };
    super::stack_objects::apply(&mut lines, 0, &facts, &[]);
    let text = lines.join("\n");
    for line in [
        "    fill(&frame.obj_20);",
        "    uint64_t v = rsp - 0x48 - (rcx & 0xfffffffffffffff0) + 0x20;",
        "    use(v, &frame.obj_20);",
        "    return frame.obj_20.f_0;",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
}

/// `struct Pkt { int kind, n; uint8_t data[120]; } p; p.kind = rdi;
/// memset(p.data, 3, 120); p.data[rsi & 63] = 9; return send(&p);`: the
/// buffer the library call shows is a part of the object `send` is given.
#[test]
fn a_buffer_beside_other_uses_of_the_frame_is_a_part_of_it() {
    let (shown, _) = framed(
        "\
uint32_t f(uint32_t rdi, uint32_t rsi) {
    uint8_t buf_90[0x78]; /* rsp - 0x90, inferred: memset argument 0 with a size of 0x78 bytes */
    *(uint32_t*)(rsp - 0x98) = rdi;
    memset(buf_90, 3, 0x78);
    fill((const char *)buf_90, buf_90 + 4);
    *(uint16_t*)buf_90 = 1;
    *(uint8_t*)(buf_90 + 2) = 2;
    *(uint8_t*)(rsp + (uint64_t)(rsi & 63) - 0x90) = 9;
    return send(rsp - 0x98);
}",
        Some(-0xa8),
    );
    assert!(!shown.contains("buf_"), "{shown}");
    assert!(
        shown.lines().all(|line| !line.contains("rsp")
            || line.starts_with("    struct frame_f frame")
            || line.starts_with("//")),
        "{shown}"
    );
    let at = |text: &str| assert!(shown.contains(text), "{text}:\n{shown}");
    at("memset(&frame.obj_90, 3, 0x78);");
    at("frame.obj_90.f_0 = 1;");
    at("frame.obj_90.f_2 = 2;");
    at("return send(&frame.obj_98);");
    // The objects lie in the frame as the stack pointer says.
    at("struct frame_f {\n    uint8_t pad_0[0x10];\n    struct obj_98 obj_98;\n");
}

/// `char b[0x40]; memset(b, 1, 0x20); memset(b + 0x20, 2, 0x20); return
/// sum(b, 0x40);`: the two buffers are one array, whose second half `sum`
/// reads through the address of the first.
#[test]
fn two_buffers_are_parts_of_one_frame() {
    let text = "\
uint32_t f() {
    uint8_t buf_48[0x20]; /* rsp - 0x48, inferred: memset argument 0 with a size of 0x20 bytes */
    uint8_t buf_28[0x20]; /* rsp - 0x28, inferred: memset argument 0 with a size of 0x20 bytes */
    memset(buf_48, 1, 0x20);
    memset(buf_28, 2, 0x20);
    return sum(buf_48, 0x40);
}";
    let (shown, _) = framed(text, Some(-0x68));
    for line in [
        "struct frame_f {\n    uint8_t pad_0[0x20];\n    uint8_t obj_48[0x20];\n    uint8_t obj_28[0x28];\n}",
        "memset(&frame.obj_48, 1, 0x20);",
        "memset(&frame.obj_28, 2, 0x20);",
        "return sum(&frame.obj_48, 0x40);",
    ] {
        assert!(shown.contains(line), "{line}:\n{shown}");
    }
    let (shown, _) = framed(text, None);
    assert!(shown.contains("return sum(rsp - 0x48, 0x40);"), "{shown}");
}

/// Without facts about the stack the addresses stay, the buffer's too: one
/// spelling for the bytes of the frame. A buffer that only calls with a size
/// name is one of its own.
#[test]
fn a_buffer_is_an_object_only_where_nothing_else_reaches_the_frame() {
    let declared = "    uint8_t buf_90[0x78]; /* rsp - 0x90, inferred: memset argument 0 with a size of 0x78 bytes */";
    let text = |rest: &str| {
        format!(
            "uint64_t f(uint64_t rdi) {{\n{declared}\n    memset(buf_90, 0, 0x78);\n{rest}    return g(buf_90);\n}}"
        )
    };
    for rest in [
        "    h(rsp - 0x98);\n",
        "    h(rsp - 0x10);\n",
        "    *(uint8_t*)(rsp + rdi - 0x90) = 1;\n",
        "    *(uint64_t*)(rsp - 8) = rdi;\n",
    ] {
        let (shown, _) = framed(&text(rest), None);
        assert!(
            !shown.contains("buf_") && shown.contains("memset(rsp - 0x90, 0, 0x78);"),
            "{shown}"
        );
    }
    let measured = |rest: &str| {
        text(&format!("    memcpy(buf_90, rdi, 0x78);\n{rest}")).replace("g(buf_90)", "rdi")
    };
    for rest in ["", "    h(*(uint64_t*)(rsp + 0x28));\n"] {
        let (shown, _) = framed(&measured(rest), Some(-0x98));
        assert!(
            shown.contains(declared) && shown.contains("memcpy(buf_90, rdi, 0x78);"),
            "{shown}"
        );
    }
}

/// `char b[0x40]; memset(b, 1, 0x20); past(b); return sum(b, 0x40);`: the
/// 0x20 bytes of the `memset` are not all of the array the others are given.
#[test]
fn a_buffer_given_to_a_function_has_no_proven_end() {
    let text = "\
uint32_t f() {
    uint8_t buf_48[0x20]; /* rsp - 0x48, inferred: memset argument 0 with a size of 0x20 bytes */
    memset(buf_48, 1, 0x20);
    past(buf_48);
    return sum(buf_48, 0x40);
}";
    let (shown, _) = framed(text, Some(-0x68));
    assert!(
        shown.contains("    uint8_t obj_48[0x48];\n")
            && shown.contains("return sum(&frame.obj_48, 0x40);"),
        "{shown}"
    );
}

/// The readable text of a function with `facts`.
fn with(text: &str, facts: &StackFacts) -> String {
    let mut shown: Vec<String> = text.lines().map(str::to_owned).collect();
    apply_framed_with(
        &mut shown,
        true,
        &Guesses::default(),
        Some(facts),
        None,
        &[],
    );
    shown.join("\n")
}

/// A Windows function with a frame of 0x48 bytes, whose home space ends at
/// rsp - 0x28, and a register saved in the highest slot.
fn small_frame() -> StackFacts {
    StackFacts {
        entered_by_call: true,
        microsoft: true,
        calls: true,
        lowest: -0x48,
        stored: [(-8, 8)].into(),
        ..StackFacts::default()
    }
}

/// `long a[4]; a[0] = x; f(a); return a[0];`: the one object of the frame,
/// between the space of its callees and the saved register, is a variable
/// with all the bytes there.
#[test]
fn the_only_object_of_a_frame_is_a_variable() {
    let text = "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint64_t*)(rsp - 0x28) = rcx;\n\
         \x20   fill(rsp - 0x28);\n\
         \x20   return *(uint64_t*)(rsp - 0x28);\n\
         }";
    assert_eq!(
        with(text, &small_frame()),
        "struct obj_28 {\n\
         \x20   uint64_t f_0;\n\
         \x20   uint8_t pad_8[0x18];\n\
         } __attribute__((packed));\n\
         // guesses: 1 marked /*~*/ (stack frame 1)\n\
         uint64_t f(uint64_t rcx) {\n\
         \x20   struct obj_28 local_28 __attribute__((aligned(16))) /*~*/;\n\
         \x20   local_28.f_0 = rcx;\n\
         \x20   fill(&local_28);\n\
         \x20   return local_28.f_0;\n\
         }"
    );
    let bytes = with(
        "void f() {\n\
         \x20   fill(rsp - 0x28);\n\
         \x20   show(rsp - 0x28);\n\
         }",
        &small_frame(),
    );
    assert!(
        bytes.contains("    uint8_t local_28[0x20] __attribute__((aligned(16))) /*~*/;")
            && bytes.contains("    fill(local_28);\n    show(local_28);\n"),
        "{bytes}"
    );
}

/// What may reach a byte beside the object keeps the frame in one piece:
/// `fill(&a[1])`, whose callee may use `a[0]`; another object; an index; a
/// pointer kept in a variable; an address the text does not show.
#[test]
fn an_object_with_bytes_beside_it_stays_in_the_frame() {
    let body = |rest: &str, at: &str| {
        format!(
            "uint64_t f(uint64_t rcx) {{\n\
             \x20   fill(rsp - {at});\n{rest}\
             \x20   return *(uint64_t*)(rsp - {at});\n\
             }}"
        )
    };
    let framed = |text: &str, facts: &StackFacts| {
        let shown = with(text, facts);
        assert!(shown.contains("struct frame_f frame"), "{shown}");
        assert!(!shown.contains("local_"), "{shown}");
    };
    framed(&body("", "0x20"), &small_frame());
    framed(&body("    show(rsp - 0x18);\n", "0x28"), &small_frame());
    framed(
        &body("    *(uint64_t*)(rsp - 0x28 + rcx * 8) = 1;\n", "0x28"),
        &small_frame(),
    );
    framed(
        &body(
            "    uint64_t v1 = rsp - 0x28;\n    *(uint64_t*)(v1 - 8) = 1;\n",
            "0x28",
        ),
        &small_frame(),
    );
    let hidden = StackFacts {
        addresses: [-0x28, -0x30].into(),
        ..small_frame()
    };
    framed(&body("", "0x28"), &hidden);
    // Without a call of its own the space below is no callee's.
    let leaf = StackFacts {
        calls: false,
        ..small_frame()
    };
    framed(&body("", "0x28"), &leaf);
}

/// A type a callee takes: the object is one where nothing else can lie
/// beside it, `struct Pair a[2]; f(a, n)` is not.
#[test]
fn the_only_object_has_its_type_where_no_second_one_fits() {
    let pair = super::stack_types::ObjectType {
        spelled: "struct Pair".to_owned(),
        bytes: 0x10,
        scalars: Default::default(),
        shared: Vec::new(),
        parts: Vec::new(),
        settled: true,
        variable: None,
        sole: false,
        bounded: false,
        counted: false,
        fixed: false,
    };
    let text = "void f() {\n\
         \x20   fill(rsp - 0x28);\n\
         \x20   show(rsp - 0x28);\n\
         }";
    let mut facts = small_frame();
    facts.typed.insert(-0x28, pair);
    let shown = with(text, &facts);
    assert!(shown.contains("    struct Pair obj_28;\n"), "{shown}");
    // A second saved register: 8 bytes are left.
    facts.stored.insert((-0x10, 8));
    let shown = with(text, &facts);
    assert!(
        shown.contains("    struct Pair local_28 /*~*/;\n")
            && shown.contains("    fill(&local_28);\n"),
        "{shown}"
    );
    // Something is given the address without a type.
    facts.typed.get_mut(&-0x28).unwrap().settled = false;
    assert!(with(text, &facts).contains("    struct Pair obj_28;\n"));
    facts.stored.insert((-0x18, 8));
    assert!(with(text, &facts).contains("    struct Pair local_28 /*~*/;\n"));
}

#[test]
fn an_address_converted_for_an_argument_is_one_of_an_object() {
    let body = |argument: &str| {
        let (text, _) = readable(&format!(
            "void f(uint64_t rcx) {{\n\
             \x20   *(uint64_t*)(rsp - 0x20) = rcx;\n\
             \x20   *(uint64_t*)(rsp - 0x28) = 1;\n\
             \x20   g({argument});\n\
             \x20   h(rsp - 0x28);\n\
             }}",
        ));
        text
    };
    let bare = body("rsp - 0x28");
    assert!(bare.contains("g(&frame.obj_28);"), "{bare}");
    for cast in [
        "(struct T *)",
        "(struct n::T<int, 1> *)(void *)",
        "(const char *)",
    ] {
        let text = body(&format!("{cast}(rsp - 0x28)"));
        assert_eq!(text, bare.replace("g(&", &format!("g({cast}&")), "{cast}");
    }
    // What is added to it, and an integer, are none.
    for other in [
        "(char *)(rsp - 0x28) + rcx",
        "(uint64_t)(rsp - 0x28)",
        "2 * (rsp - 0x28)",
    ] {
        let text = body(other);
        assert!(text.contains("(uint64_t)&frame.obj_28"), "{text}");
    }
}

/// A frame of two variables the debug information names is those variables,
/// unless something in the function depends on how they lie to each other.
#[test]
fn variables_of_the_debug_information_need_no_frame_structure() {
    let variable = |name: &str, bytes: i64| super::stack_types::ObjectType {
        spelled: format!("struct {name}_t"),
        bytes,
        scalars: Default::default(),
        shared: Vec::new(),
        parts: vec![(0, "struct base_t".to_owned(), "__base_0".to_owned())],
        settled: true,
        variable: Some((name.to_owned(), format!("struct {name}_t {name}"))),
        sole: true,
        bounded: true,
        counted: false,
        fixed: false,
    };
    // `two` has the place and the size vector instructions of `fill` may want.
    // void f(void) { struct one_t one; struct two_t two; fill(&one, &two); ... }
    let facts = || {
        let mut facts = StackFacts {
            entered_by_call: true,
            lowest: -0x68,
            microsoft: true,
            calls: true,
            ..StackFacts::default()
        };
        facts.typed.insert(-0x48, variable("one", 0xc));
        facts.typed.insert(-0x38, variable("two", 0x10));
        facts
    };
    let shown = |line: &str, facts: &StackFacts| {
        let text = format!("void f(uint64_t rcx) {{\n    fill(rsp - 0x48, rsp - 0x38);\n{line}}}");
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let guesses = apply_framed_with(
            &mut lines,
            true,
            &Guesses::default(),
            Some(facts),
            None,
            &[],
        );
        let text = lines.join("\n");
        let apart = text.contains("    struct one_t one;\n    struct two_t two");
        assert_ne!(apart, text.contains("struct frame_f frame "), "{text}");
        assert_eq!(guesses.count(Candidate::StackFrame), usize::from(!apart));
        (apart, text)
    };
    let (_, text) = shown("", &facts());
    assert_eq!(
        text,
        "void f(uint64_t rcx) {\n\
         \x20   struct one_t one;\n\
         \x20   struct two_t two __attribute__((aligned(16)));\n\
         \x20   fill(&one, &two);\n\
         }"
    );
    for (line, apart) in [
        // The variable's own size, and a number no size in this frame is.
        ("    memset(rsp - 0x38, 0, 0x10);\n", true),
        ("    g(rsp - 0x48, 0x2000);\n", true),
        ("    *(uint128_t*)(rsp - 0x38) = 0;\n", true),
        // The variable and a structure in it; another structure may be larger.
        ("    g(*(struct one_t*)(rsp - 0x48));\n", true),
        ("    g(*(struct base_t*)(rsp - 0x48));\n", true),
        ("    g(*(struct other_t*)(rsp - 0x48));\n", false),
        // Both at once, and the bytes between them.
        ("    memset(rsp - 0x48, 0, 0x20);\n", false),
        ("    __stosq(rsp - 0x48, 0, 4);\n", false),
        ("    *(uint128_t*)(rsp - 0x48) = 0;\n", false),
        ("    *(uint32_t*)(rsp - 0x3c) = 0;\n", false),
        // The next one by the address of the first.
        ("    *(uint32_t*)(rsp - 0x48 + rcx * 4) = 0;\n", false),
        (
            "    uint64_t v1 = rsp - 0x48;\n    *(uint32_t*)(v1 + 0x10) = 0;\n",
            false,
        ),
        ("    g(rsp - 0x48 + 0x10);\n", false),
        ("    __opaque(\"xsave [rsp]\", memory);\n", false),
        // Something else of the name.
        ("    two(rcx);\n", false),
    ] {
        let (found, text) = shown(line, &facts());
        assert_eq!(found, apart, "{text}");
    }
    let (_, text) = shown(
        "    h(\"frame.two\", rsp - 0x38 /* frame.two */);\n",
        &facts(),
    );
    assert!(text.contains("h(\"frame.two\", &two /* two */);"), "{text}");
    let with = |change: &dyn Fn(&mut StackFacts)| {
        let mut facts = facts();
        change(&mut facts);
        shown("", &facts).0
    };
    // What the text does not show: a store and an address in one of them,
    // a store of both, an address beside them, a frame of unknown size.
    assert!(with(&|facts| {
        facts.stored.extend([(-0x48, 8), (-0x18, 8)]);
        facts.addresses.extend([-0x48, 0x10]);
    }));
    assert!(!with(&|facts| facts.stored.extend([(-0x40, 0x10)])));
    assert!(!with(&|facts| facts.addresses.extend([-0x20])));
    assert!(!with(&|facts| facts.variable.extend([-0x68])));
    // One in them that the text does not show: a callee may be given it.
    assert!(!with(&|facts| facts.addresses.extend([-0x40])));
    // Another variable has the bytes too, a callee may reach past its own, or
    // no debug information says it.
    assert!(!with(&|facts| {
        facts.typed.get_mut(&-0x48).unwrap().bounded = false;
    }));
    assert!(!with(&|facts| {
        facts.typed.get_mut(&-0x38).unwrap().sole = false;
    }));
    assert!(!with(&|facts| {
        facts.typed.get_mut(&-0x38).unwrap().variable = None;
    }));
}
