//! No `case` label behind the value a variable of the `switch` starts with
//! (the readable view).
//!
//! ```c
//! switch (v1) {
//! case 0:
//!     uint32_t v2 = f(rcx);
//!     g(v2, v2);
//!     break;
//! case 1:
//!     ...
//! ```
//!
//! C++ refuses the jump to `case 1:` past `v2 = f(rcx)`, whose block is the
//! whole `switch`. `uint32_t v2;` stands above the statements of the function
//! then, and `v2 = f(rcx);` in the `case`. A declaration stays as it is where
//! no label follows it, and where [`rises`] cannot say the same in two parts.

use super::guesses::declaration;
use super::loop_blocks::{above, rises, times_made};
use super::text_flow::code;
use super::unread_text::parameters;

/// The lines that stand in a `switch` itself, in no block of a `case`, in
/// front of its last label, and may give a variable its first value.
fn passed(body: &[String]) -> Vec<usize> {
    // The head's kind, and the lines since the last label of the `switch`.
    let mut open: Vec<(bool, Vec<usize>)> = Vec::new();
    let mut out = Vec::new();
    for (at, line) in body.iter().enumerate() {
        let text = code(line);
        if text.starts_with('}') {
            open.pop();
        }
        if let Some((true, lines)) = open.last_mut() {
            if text.starts_with("case ") || text.starts_with("default:") {
                out.append(lines);
            } else if text.contains(" = ") {
                lines.push(at);
            }
        }
        if text.ends_with('{') {
            open.push((text.starts_with("switch ("), Vec::new()));
        }
    }
    out.sort_unstable();
    out
}

/// Declares the variables above the statements: see the module.
pub(super) fn apply(lines: &mut Vec<String>) {
    let Some(at) = declaration(lines) else {
        return;
    };
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return;
    };
    let body = &lines[at + 1..at + 1 + end];
    let passed = passed(body);
    if passed.is_empty() {
        return;
    }
    let own = parameters(&lines[at]);
    let times = times_made(body);
    let rising: Vec<_> = (passed.into_iter())
        .filter_map(|line| rises(body, line, &own, &times))
        .collect();
    if rising.is_empty() {
        return;
    }
    if let Some(new) = above(body, &rising) {
        lines.splice(at + 1..at + 1 + end, new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(body: &str) -> String {
        let mut lines: Vec<String> = std::iter::once("void f(uint64_t rcx) {")
            .chain(body.lines())
            .chain(["}"])
            .map(str::to_owned)
            .collect();
        apply(&mut lines);
        lines[1..lines.len() - 1].join("\n")
    }

    #[test]
    fn a_value_in_front_of_another_label_is_an_assignment() {
        let text = "    uint32_t v1;
    v1 = h(rcx);
    switch (v1) {
    case 0:
        uint32_t v2 = f(rcx);
        struct S *v3 = (struct S *)rcx;
        const struct L<int, struct S *> *v6 = h(rcx);
        enum N::Kind v7 = v6->kind;
        __m128 v8 = _mm_set_ss(v7);
        __m128d v9 = _mm_castps_pd(v8);
        __m128i v10 = _mm_castps_si128(v8);
        g(v2, v3);
        break;
    case 1:
        if (rcx != 0) {
            uint32_t v4 = f(rcx);
            g(v4, v4);
        }
        break;
    default:
        uint32_t v5 = f(rcx);
        g(v5, v5);
    }";
        let now = "    uint32_t v1, v2;
    struct S *v3;
    const struct L<int, struct S *> *v6;
    enum N::Kind v7;
    __m128 v8;
    __m128d v9;
    __m128i v10;
    v1 = h(rcx);
    switch (v1) {
    case 0:
        v2 = f(rcx);
        v3 = (struct S *)rcx;
        v6 = h(rcx);
        v7 = v6->kind;
        v8 = _mm_set_ss(v7);
        v9 = _mm_castps_pd(v8);
        v10 = _mm_castps_si128(v8);
        g(v2, v3);
        break;
    case 1:
        if (rcx != 0) {
            uint32_t v4 = f(rcx);
            g(v4, v4);
        }
        break;
    default:
        uint32_t v5 = f(rcx);
        g(v5, v5);
    }";
        assert_eq!(declared(text), now);
    }

    #[test]
    fn a_block_of_a_case_ends_before_the_next_label() {
        let text = "    switch (rcx) {
    case 0: {
        uint32_t v2 = f(rcx);
        g(v2, v2);
        break;
    }
    case 1:
        switch (h(rcx)) {
        case 7:
            uint32_t v3 = f(rcx);
            g(v3, v3);
        }
        break;
    default:
        g(1, 2);
    }";
        assert_eq!(declared(text), text);
    }

    #[test]
    fn what_two_parts_do_not_say_stays() {
        let of = |line: &str| {
            format!(
                "    switch (rcx) {{\n    case 0:\n        {line}\n        break;\n    case 1:\n        g(1);\n    }}"
            )
        };
        for line in [
            "struct S v2 = *(struct S *)rcx;",
            "struct S &v2 = *(struct S *)rcx;",
            "uint32_t v2 = f(rcx), v3 = 1;",
            "uint32_t rcx = 1;",
            "for (uint32_t v2 = 0; v2 < 9; v2++) g(v2);",
        ] {
            assert_eq!(declared(&of(line)), of(line));
        }
    }
}
