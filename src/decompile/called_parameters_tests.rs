use super::super::guesses::{Candidate, Guesses, apply};

fn readable(text: &str) -> (String, usize) {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let guesses = apply(&mut lines, true, &Guesses::default());
    (lines.join("\n"), guesses.count(Candidate::CalledParameter))
}

/// `int f(int (*visit)(struct item *, int), struct item *i)
/// { return visit(i, 3) + 1; }`
#[test]
fn a_called_parameter_is_a_pointer_to_a_function_of_what_its_call_lists() {
    let (text, count) = readable(
        "uint64_t f(uint64_t rcx, uint64_t rdx) {\n\
         \x20   return (uint32_t)(*rcx)(rdx, 3) + 1;\n\
         }",
    );
    assert_eq!(count, 1, "{text}");
    assert!(
        text.contains("uint64_t f(uint64_t (*rcx)(uint64_t, uint64_t) /*~*/, uint64_t rdx) {"),
        "{text}"
    );
    assert!(text.contains("(called parameter 1)"), "{text}");
}

#[test]
fn a_call_whose_result_nothing_reads_is_of_a_function_that_gives_none() {
    let (text, _) = readable(
        "void f(uint64_t rcx, uint64_t rdx) {\n\
         \x20   if (rdx != 0) (*rdx)(rcx);\n\
         \x20   g(rdx, 1);\n\
         }",
    );
    assert!(text.contains("void (*rdx)(uint64_t) /*~*/) {"), "{text}");
    let (text, _) = readable(
        "void f(uint64_t rcx) {\n\
         \x20   uint64_t v1 = (*rcx)(\"n=%d\");\n\
         \x20   return /*~ v1 */;\n\
         }",
    );
    assert!(text.contains("f(void (*rcx)(uint64_t) /*~*/) {"), "{text}");
    // A conversion is no condition.
    let (text, _) = readable(
        "void f(uint64_t rcx) {\n\
         \x20   if ((uint32_t)(*rcx)()) g();\n\
         }",
    );
    assert!(text.contains("f(uint64_t (*rcx)(void) /*~*/) {"), "{text}");
}

#[test]
fn numbers_a_call_passes_and_gives_are_in_the_prototype() {
    let (text, _) = readable(
        "float f(uint64_t rcx, float xmm1) {\n\
         \x20   float v1 = (*rcx)(/*float*/ xmm1, 2) /*~*/;\n\
         \x20   return v1 + v1;\n\
         }",
    );
    assert!(
        text.contains("f(float (*rcx)(float, uint64_t) /*~*/, float xmm1)"),
        "{text}"
    );
}

/// The mark of a `float` no call shows stands behind the parameter, and the
/// passes that read the declaration find the same as without it.
#[test]
fn the_mark_of_a_float_parameter_hides_nothing_from_the_passes() {
    let text = |mark: &str| {
        format!(
            "float f(float xmm0{mark}, uint64_t rdx, float xmm2{mark}) {{\n\
             \x20   float v1 = (*rdx)(/*float*/ xmm2, 2) /*~*/;\n\
             \x20   return v1 + xmm0;\n\
             }}"
        )
    };
    let (marked, count) = readable(&text(" /*~*/"));
    assert_eq!(count, 1, "{marked}");
    assert!(
        marked.contains(
            "f(float xmm0 /*~*/, float (*rdx)(float, uint64_t) /*~*/, float xmm2 /*~*/) {"
        ),
        "{marked}"
    );
    assert!(
        marked.contains("(called parameter 1, float parameter 2)"),
        "{marked}"
    );
    let code = |text: &str| -> String {
        (text.lines().filter(|line| !line.starts_with("//")))
            .map(|line| line.to_owned() + "\n")
            .collect()
    };
    let (plain, _) = readable(&text(""));
    assert_eq!(
        code(&marked)
            .replace("xmm0 /*~*/", "xmm0")
            .replace("xmm2 /*~*/", "xmm2"),
        code(&plain)
    );
}

/// The text does not know what such calls pass: the prototype says nothing
/// of its parameters.
#[test]
fn a_call_with_arguments_not_known_leaves_the_list_open() {
    for call in [
        "(*rcx)(?);",
        "(*rcx)(1, /*?*/ rdx);",
        "(*rcx)(1);\n    (*rcx)(1, 2);",
        "(*rcx)(1, 2);\n    (*rcx)(1);\n    (*rcx)(1);",
    ] {
        let (text, count) = readable(&format!("void f(uint64_t rcx) {{\n    {call}\n}}"));
        assert_eq!(count, 1, "{text}");
        assert!(text.contains("void f(void (*rcx)() /*~*/) {"), "{text}");
    }
}

#[test]
fn a_parameter_that_is_a_number_or_not_called_itself_stays() {
    for body in [
        // What it points to is called.
        "(**rcx)(1);",
        "(*rcx[2])(rcx);",
        // Written over: not the parameter that is called.
        "rcx = g();\n    (*rcx)(1);",
        // Computed with.
        "(*rcx)(rcx & 0xff);",
        "(*rcx)(1);\n    v1 = (uint32_t)rcx;",
        "(*rcx)(1);\n    v1 = rcx + 8;",
        // Two registers of a result are of no type of C.
        "v1 = (*rcx)(1);\n    v2 = __result_rdx();",
        // Only in a comment.
        "g(1 /* (*rcx)(1) */);",
        "g(rcx);",
    ] {
        let (text, count) = readable(&format!("void f(uint64_t rcx) {{\n    {body}\n}}"));
        assert_eq!(count, 0, "{text}");
        assert!(text.contains("void f(uint64_t rcx) {"), "{text}");
    }
    // It has a name, so a type somebody gave it.
    let (_, count) = readable("void f(uint64_t handle) {\n    (*handle)(1);\n}");
    assert_eq!(count, 0);
}

/// Each of these is the code of a function without a result as well: a jump
/// to it, and what it leaves in RAX behind a caller that gives nothing.
#[test]
fn a_result_only_handed_back_is_not_known() {
    for body in [
        "return (*rcx)(rdx);",
        "if (rdx != 0) return (*rcx)(rdx);\n    return 0;",
        "return /*?*/ (uint32_t)(*rcx)(rdx) /* tail call */;",
        "uint64_t v1 = (*rcx)(rdx);\n    return /*?*/ v1;",
        "v1 = rdx;\n    if (v1 != 0) v1 = (*rcx)(rdx);\n    return /*?*/ v1;",
        // The value read is another one.
        "v1 = (*rcx)(rdx);\n    v1 = rdx + 1;\n    return v1 * 2;",
        "if (rdx != 0) {\n        v1 = (*rcx)(rdx);\n    }\n    v1 = 5;\n    g(v1);",
        "uint64_t v1 = (*rcx)(rdx);\n    g(rdx, /*?*/ v1);",
    ] {
        let source = format!("uint64_t f(uint64_t rcx, uint64_t rdx) {{\n    {body}\n}}");
        let (text, count) = readable(&source);
        assert_eq!(count, 1, "{text}");
        let open = "f(/*?*/ auto (*rcx)(uint64_t) /*~*/, uint64_t rdx) {";
        assert!(text.contains(open), "{text}");
    }
    for body in [
        "return (uint32_t)(*rcx)(rdx) + 1;",
        "return (*rcx)(rdx) == 0;",
        "uint64_t v1 = (*rcx)(rdx);\n    if (v1 == 0) g();\n    return v1;",
        "v1 = (*rcx)(rdx);\n    v1 = v1 + 1;\n    return v1;",
        "v1 = (*rcx)(rdx);\n    g(v1);\n    v1 = 5;",
        "*(uint64_t*)rdx = (*rcx)(rdx);",
        "(*rcx)(rdx);\n    if ((*rcx)(rdx) != 0) g();",
        "while ((*rcx)(rdx)) g();",
    ] {
        let source = format!("uint64_t f(uint64_t rcx, uint64_t rdx) {{\n    {body}\n}}");
        let (text, _) = readable(&source);
        let known = "f(uint64_t (*rcx)(uint64_t) /*~*/, uint64_t rdx) {";
        assert!(text.contains(known), "{text}");
    }
}
