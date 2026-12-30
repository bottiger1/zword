//! Returns of a `float` or `double` function that hand on what a call left in
//! XMM0 although the callee's prototype returns no number: the call may not
//! come back, or the prototype be wrong. The value is not known to be the
//! result, so the return is marked.

use std::collections::BTreeSet;

use super::{
    Context, KEPT_OVER_CALL, LineEdit, SourceLine, argument_list, direct_calls,
    members::MemberCall, surround,
};
use crate::types::{model::Signature, operand};

const RETURNED_XMM0: &str = "__result_xmm0";
pub(super) const MARK: &str = "/*?*/ ";
const NOTE: &str = " /* the prototype returns no float; this function returns XMM0 */";

impl Context<'_> {
    fn numberless(&self, signature: &Signature) -> bool {
        self.hidden_return(signature) == Ok(None)
            && !self.returned_in_xmm0(signature, 4)
            && !self.returned_in_xmm0(signature, 8)
    }

    /// Whether one of `calls`, the calls through pointers of `line`, that is
    /// no argument of another call, has a prototype that returns no number.
    pub(super) fn any_numberless(&self, line: &SourceLine, calls: &[MemberCall]) -> bool {
        let code = operand::code(&line.text).unwrap_or_default();
        (calls.iter()).any(|call| outermost(&code, call.start) && self.numberless(&call.signature))
    }

    /// Whether a call in the bytes `within` of `line` is one of a callee whose
    /// prototype returns no number.
    pub(super) fn calls_numberless(&self, line: &SourceLine, within: (usize, usize)) -> bool {
        let code = operand::code(&line.text).unwrap_or_default();
        let inside = |at: usize| (within.0..within.1).contains(&at) && outermost(&code, at);
        (self.member_calls.iter())
            .any(|call| inside(call.start) && self.numberless(&call.signature))
            || direct_calls(line)
                .into_iter()
                .any(|(callee, at)| inside(at) && self.direct_numberless(callee))
    }

    fn direct_numberless(&self, callee: u64) -> bool {
        self.runtime_number(callee).is_none()
            && (self.callee_signature(callee)).is_some_and(|signature| self.numberless(&signature))
    }

    /// Marks the returns of what a call of a callee without a number left in
    /// XMM0. `members`: the lines of such calls through pointers.
    pub(super) fn mark_numberless(
        &self,
        lines: &[SourceLine],
        members: &BTreeSet<usize>,
        edits: &mut [Vec<LineEdit>],
    ) {
        let codes: Vec<String> = (lines.iter())
            .map(|line| operand::code(&line.text).unwrap_or_default())
            .collect();
        let mut names = BTreeSet::new();
        // The lines that set one of `names` so.
        let mut set = BTreeSet::new();
        let mut returns = BTreeSet::new();
        for (index, line) in lines.iter().enumerate() {
            let direct = (direct_calls(line).into_iter())
                .rfind(|&(_, start)| outermost(&codes[index], start));
            let direct = direct.filter(|&(callee, _)| self.direct_numberless(callee));
            if direct.is_none() && !members.contains(&index) {
                continue;
            }
            let mut found = false;
            // `float v1 = f(x);`, and `v1 = f(x);` of a `float v1;`
            let code = codes[index].trim();
            if let Some((name, value)) = assigned(code)
                && (code.starts_with("float ")
                    || code.starts_with("double ")
                    || (self.spellings.get(name))
                        .is_some_and(|ty| matches!(ty.as_str(), "float" | "double")))
                && one_call(value)
                && handed(value).is_none()
            {
                names.insert(name.to_owned());
                set.insert(index);
                found = true;
            }
            // Up to the next call, which leaves its own.
            for (at, code) in codes.iter().enumerate().skip(index).take(4) {
                if at > index
                    && (!direct_calls(&lines[at]).is_empty()
                        || code.contains(")(")
                        || code.trim() == "}")
                {
                    break;
                }
                for (start, statement) in statements(code) {
                    if let Some((offset, value)) = returned(statement) {
                        if handed(value) == Some(RETURNED_XMM0) {
                            returns.insert((at, start + offset));
                            found = true;
                        }
                    } else if let Some((name, value)) = assigned(statement)
                        && handed(value) == Some(RETURNED_XMM0)
                    {
                        names.insert(name.to_owned());
                        set.insert(at);
                        found = true;
                    }
                }
            }
            if found
                && let Some((_, start)) = direct
                && let Some(open) = lines[index].text[start..]
                    .find('(')
                    .map(|open| start + open)
                && let Some((_, close)) = argument_list(&lines[index].text, open)
            {
                self.note_after(close + 1, NOTE.to_owned(), &mut edits[index]);
            }
        }
        // The copies of it, and the returns of one.
        loop {
            let known = names.len();
            for (at, code) in codes.iter().enumerate() {
                for (_, statement) in statements(code) {
                    if returned(statement).is_none()
                        && let Some((name, value)) = assigned(statement)
                        && handed(value).is_some_and(|value| names.contains(value))
                    {
                        names.insert(name.to_owned());
                        set.insert(at);
                    }
                }
            }
            if names.len() == known {
                break;
            }
        }
        for (index, code) in codes.iter().enumerate() {
            for (start, statement) in statements(code) {
                if let Some((offset, value)) = returned(statement)
                    && handed(value).is_some_and(|value| {
                        names.contains(value)
                            && set_before(&codes, index, value).is_none_or(|at| set.contains(&at))
                    })
                {
                    returns.insert((index, start + offset));
                }
            }
        }
        for (index, at) in returns {
            if lines[index].text[at..].starts_with(MARK) {
                continue;
            }
            let mark = LineEdit {
                start: at,
                end: at,
                text: MARK.to_owned(),
                kind: "return",
                was: String::new(),
            };
            if !surround(&mut edits[index], vec![mark]) && self.unproven.get().is_none() {
                self.unproven.set(Some(KEPT_OVER_CALL));
            }
        }
    }
}

/// Whether `value` is one call and nothing done with its result: no
/// `(float)f(x)`, no `f(x) + 1.0f`.
fn one_call(value: &str) -> bool {
    let value = value.trim();
    value.ends_with(')')
        && !value.starts_with("(float)")
        && !value.starts_with("(double)")
        && operand::operators(value, 0, value.len()).is_empty()
}

/// Whether the call at `start` stands in the arguments of no other: what it
/// leaves in XMM0 is still there after the statement.
fn outermost(code: &str, start: usize) -> bool {
    let bytes = code.as_bytes();
    let mut closed = 0;
    for at in (0..start.min(bytes.len())).rev() {
        match bytes[at] {
            b')' => closed += 1,
            b'(' if closed > 0 => closed -= 1,
            // `f(`, `(*f)(`, `v->f(`, no `if (` and no `(f(x))`.
            b'(' if at > 0
                && (bytes[at - 1].is_ascii_alphanumeric()
                    || matches!(bytes[at - 1], b'_' | b')' | b'>')) =>
            {
                return false;
            }
            _ => {}
        }
    }
    true
}

/// The line before `index` that sets `name` last, where only plain lines of
/// the same block stand between: another way does not come in there.
fn set_before(codes: &[String], index: usize, name: &str) -> Option<usize> {
    let indent = |code: &str| code.len() - code.trim_start().len();
    let own = indent(&codes[index]);
    for (at, code) in codes[..index].iter().enumerate().rev() {
        if indent(code) != own || code.contains(['{', '}']) || code.trim_end().ends_with(':') {
            return None;
        }
        if assigned(code.trim()).is_some_and(|(set, _)| set == name) {
            return Some(at);
        }
    }
    None
}

/// The statements of a line of code, and where each starts.
fn statements(code: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut start = 0;
    code.split_inclusive(';').filter_map(move |piece| {
        let at = start;
        start += piece.len();
        Some((at, piece.strip_suffix(';')?))
    })
}

/// The value `statement` returns, and where the text of it starts, a note
/// before it included.
fn returned(statement: &str) -> Option<(usize, &str)> {
    let keyword = statement.rfind("return ")?;
    let before = statement[..keyword].chars().next_back();
    if before.is_some_and(|before| before.is_ascii_alphanumeric() || before == '_') {
        return None;
    }
    let at = keyword + "return ".len();
    Some((at, &statement[at..]))
}

/// The variable `statement` sets, and the value.
fn assigned(statement: &str) -> Option<(&str, &str)> {
    let (place, value) = statement.split_once(" = ")?;
    let name = place.rsplit([' ', ')']).next()?;
    (!name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
    .then_some((name, value.trim_end_matches(';')))
}

/// The one name `value` is, or the low lane or the bits of: `v1`,
/// `_mm_cvtss_f32((__m128)v1)`, `__float_from_bits((uint32_t)v1)`.
fn handed(value: &str) -> Option<&str> {
    const READS: [&str; 13] = [
        "_mm_cvtss_f32",
        "_mm_cvtsd_f64",
        "__float_from_bits",
        "__double_from_bits",
        "__float_bits",
        "__double_bits",
        "uint32_t",
        "uint64_t",
        "uint128_t",
        "float",
        "double",
        "__m128",
        "__m128d",
    ];
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let lane = value.trim_end().strip_suffix("[0]").unwrap_or(value);
    if !lane
        .chars()
        .all(|c| word(c) || matches!(c, ' ' | '(' | ')'))
    {
        return None;
    }
    let mut names = lane
        .split(|c| !word(c))
        .filter(|name| !name.is_empty() && !READS.contains(name));
    let name = names.next()?;
    (names.next().is_none() && !name.starts_with(|c: char| c.is_ascii_digit())).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_value_a_return_hands_on() {
        for (value, name) in [
            ("v1", Some("v1")),
            (
                "_mm_cvtss_f32((__m128)__result_xmm0())",
                Some(RETURNED_XMM0),
            ),
            ("__float_from_bits((uint32_t)v2)", Some("v2")),
            ("v1[0]", Some("v1")),
            // Computed, a load, a constant, and a conversion.
            ("v1 + 1.0f", None),
            ("*v1", None),
            ("1.0f", None),
            ("(float)(int32_t)v1", None),
        ] {
            assert_eq!(handed(value), name, "{value}");
        }
    }

    #[test]
    fn the_line_that_sets_what_a_return_shows() {
        let codes = [
            "    if (k) {",
            "        v1 = f(k);",
            "        return v1;",
            "    }",
            "    v1 = 2.0f;",
            "    return v1;",
            "    v1 = 1.0f;",
            "    if (k) {",
            "    }",
            "    return v1;",
        ]
        .map(str::to_owned);
        for (at, set) in [(2, Some(1)), (5, Some(4)), (9, None)] {
            assert_eq!(set_before(&codes, at, "v1"), set, "{at}");
        }
    }

    #[test]
    fn a_call_in_the_arguments_of_another_is_not_the_last() {
        for (code, call, holds) in [
            ("    float v1 = far(pick(a));", "pick", false),
            ("    float v1 = far(pick(a));", "far", true),
            ("    (*v2)(pick(a), 1);", "pick", false),
            ("    if (k > (3 + n)) stop(k);", "stop", true),
            ("    (stop(k));", "stop", true),
        ] {
            assert_eq!(outermost(code, code.find(call).unwrap()), holds, "{code}");
        }
        assert!(one_call("far(pick(a))") && !one_call("(float)count(a)"));
        assert!(!one_call("far(a) + 1.0f"));
    }
}
