//! The `--readable` view (`guesses`).

use serde_json::json;

use super::guesses::{Candidate, Guesses, apply, apply_answer};

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

fn readable(text: &str) -> (String, Guesses) {
    let mut shown = lines(text);
    let guesses = apply(&mut shown, true, &Guesses::default());
    (shown.join("\n"), guesses)
}

#[test]
fn equality_compares_without_nan_tests_read_as_operators() {
    let (text, guesses) = readable(
        "void f(float a, float b) {\n\
         \x20   if (islessgreater(a, b)) g();\n\
         \x20   if (!islessgreater(a * a + b, 0.0f) && h()) g();\n\
         \x20   v = (uint8_t)islessgreater(a, b);\n\
         \x20   w = islessgreater(*(float*)(p + 4), a) ? 1 : 2;\n\
         \x20   puts(\"islessgreater(a, b)\");\n\
         }",
    );
    assert_eq!(
        text,
        "// guesses: 4 marked /*~*/ (compare without NaNs 4)\n\
         void f(float a, float b) {\n\
         \x20   if (a != b /*~*/) g();\n\
         \x20   if (a * a + b == 0.0f /*~*/ && h()) g();\n\
         \x20   v = (uint8_t)(a != b) /*~*/;\n\
         \x20   w = *(float*)(p + 4) != a /*~*/ ? 1 : 2;\n\
         \x20   puts(\"islessgreater(a, b)\");\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::NoNanCompare), 4);
}

#[test]
fn compares_whose_operands_are_tested_for_nans_stay() {
    let text = "void f(float a, float b) {\n\
                \x20   if (islessgreater(a, b) || isunordered(b, a)) g();\n\
                \x20   if (islessgreater(a & 1, b)) g();\n\
                }";
    let (shown, guesses) = readable(text);
    assert_eq!(
        shown,
        "// guesses: 1 marked /*~*/ (compare without NaNs 1)\n\
         void f(float a, float b) {\n\
         \x20   if (islessgreater(a, b) || isunordered(b, a)) g();\n\
         \x20   if ((a & 1) != b /*~*/) g();\n\
         }"
    );
    assert_eq!(guesses.total(), 1);
}

#[test]
fn a_function_returning_nothing_on_a_path_is_likely_void() {
    let (text, guesses) = readable(
        "// assumes: something unusual\n\
         uint64_t sub_1000(uint64_t *rdi) {\n\
         \x20   if (*rdi == 0) return;\n\
         \x20   uint64_t v1 = sub_2000(rdi);\n\
         \x20   if (v1 != 0) return v1;\n\
         \x20   if (rdi[1] != 0) return (v1 & 0xffffffffffffff00) | 1;\n\
         \x20   if (rdi[2] != 0) return *(uint64_t*)(rdi + 1 /* 8 bytes */);\n\
         \x20   return (**(uint64_t*)(*rdi + 8))(rdi); /* tail call */\n\
         }\n\
         void landing_pad_1100() {\n\
         \x20   return;\n\
         }",
    );
    assert_eq!(
        text,
        "// assumes: something unusual\n\
         // guesses: 1 marked /*~*/ (likely void 1)\n\
         void /*~*/ sub_1000(uint64_t *rdi) {\n\
         \x20   if (*rdi == 0) return;\n\
         \x20   uint64_t v1 = sub_2000(rdi);\n\
         \x20   if (v1 != 0) return /*~ v1 */;\n\
         \x20   if (rdi[1] != 0) return /*~ (v1 & 0xffffffffffffff00) | 1 */;\n\
         \x20   if (rdi[2] != 0) return *(uint64_t*)(rdi + 1 /* 8 bytes */);\n\
         \x20   return (**(uint64_t*)(*rdi + 8))(rdi); /* tail call */\n\
         }\n\
         void landing_pad_1100() {\n\
         \x20   return;\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::LikelyVoid), 1);
}

#[test]
fn constants_values_everywhere_and_other_types_are_not_likely_void() {
    for text in [
        "uint64_t f() {\n    if (g()) return;\n    return 0;\n}",
        "uint64_t f() {\n    if (g()) return;\n    return (uint64_t)-1;\n}",
        "uint64_t f() {\n    if (g()) return v1;\n    return v2;\n}",
        "uint32_t f() {\n    if (g()) return;\n    return v2;\n}",
        "uint64_t f() {\n    puts(\"return;\");\n    return v2; // return;\n}",
    ] {
        let (shown, guesses) = readable(text);
        assert_eq!(shown, text);
        assert_eq!(guesses.total(), 0);
    }
}

#[test]
fn guesses_of_other_layers_are_counted_and_pages_get_none() {
    let mut answer = json!({
        "offset": 0,
        "next_offset": null,
        "pseudocode": "void f(struct Class_A *rdi /*~*/) {\n    if (islessgreater(a, b)) g();\n}\n",
        "classes": {"readable": {"parameter_class": 1}},
    });
    apply_answer(&mut answer);
    assert_eq!(
        answer["pseudocode"],
        "// guesses: 2 marked /*~*/ (compare without NaNs 1, parameter class 1)\n\
         void f(struct Class_A *rdi /*~*/) {\n    if (a != b /*~*/) g();\n}\n"
    );
    assert_eq!(answer["readable"]["guesses"], 2);
    assert_eq!(answer["readable"]["candidates"]["no_nan_compare"], 1);
    let page = "uint64_t f() {\n    if (islessgreater(a, b)) return;\n";
    let mut answer = json!({"offset": 0, "next_offset": 2, "pseudocode": page});
    apply_answer(&mut answer);
    assert_eq!(answer["pseudocode"], page);
    assert_eq!(answer["readable"]["guesses"], 0);
    assert!(answer["readable"]["page"].is_string());
}
