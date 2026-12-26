//! The types a function's text declares its parameters and variables as.

use std::collections::HashMap;

/// What the declaration of a function and its body in `lines` say of each
/// name they declare: the type as [`plain`] spells it. None where two say
/// different things, and for an array or what else is no type and a name.
pub(super) fn declared_types(lines: &[String]) -> HashMap<String, Option<String>> {
    let mut out = HashMap::new();
    let Some(header) = super::guesses::declaration(lines) else {
        return out;
    };
    let parameters = (lines[header].find('('))
        .zip(lines[header].rfind(')'))
        .and_then(|(open, close)| lines[header].get(open + 1..close));
    for parameter in parts(
        &super::stack_objects::without_comments(parameters.unwrap_or("")),
        b',',
    ) {
        declare(parameter, &mut out);
    }
    for line in &lines[header + 1..] {
        if line.trim_start().starts_with("//") {
            continue;
        }
        let code = super::stack_objects::without_comments(line);
        let code = code.trim();
        // `for (int32_t i = 0; i < n; ..)` declares too.
        let code = code
            .split_once("for (")
            .map_or(code, |(_, statements)| statements);
        for statement in parts(code, b';') {
            // `if (x) uint64_t v1` is none, `{ uint64_t v1 = 2` is one.
            declare(statement.trim_start_matches(['{', ' ', '}']), &mut out);
        }
    }
    out
}

/// A type without the spaces that say nothing, and without the `const` of
/// the variable itself: `struct T *` of `struct T* const`.
pub(super) fn plain(spelling: &str) -> String {
    let mut out = String::with_capacity(spelling.len());
    let mut words = spelling.trim();
    if let Some(pointer) = words.strip_suffix("const")
        && pointer.trim_end().ends_with('*')
    {
        words = pointer;
    }
    for c in words.trim().chars() {
        if c == '*' && out.ends_with(' ') {
            out.pop();
        }
        if c != ' ' || !out.ends_with(['*', ' ']) {
            out.push(c);
        }
    }
    out
}

/// Whether the type is one of the integers by a name of C or the text's own:
/// not `bool`, whose bits C++ need not keep, nor what a typedef names.
pub(super) fn is_integer(ty: &str) -> bool {
    super::stack_locals::integral(ty)
        || !ty.is_empty()
            && ty.split(' ').all(|word| {
                matches!(
                    word,
                    "signed" | "unsigned" | "char" | "short" | "int" | "long"
                )
            })
}

/// Whether `value` as a whole is converted to a 64-bit integer:
/// `(uint64_t)&x`, not `(uint64_t)p + 8`.
pub(super) fn is_converted_whole(value: &str) -> bool {
    let value = super::stack_objects::without_comments(value);
    let Some(operand) = ["(uint64_t)", "(int64_t)"]
        .iter()
        .find_map(|cast| value.trim().strip_prefix(cast))
    else {
        return false;
    };
    // An operator stands between spaces, outside of what is in brackets.
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    for byte in operand.bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            _ if quoted => {}
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b' ' if depth == 0 => return false,
            _ => {}
        }
    }
    !operand.is_empty()
}

/// Records what the statement or parameter `code` declares, if it does.
fn declare(code: &str, out: &mut HashMap<String, Option<String>>) {
    let code = code.trim();
    let code = code.strip_prefix("extern ").unwrap_or(code);
    let left = code.split(" = ").next().unwrap_or(code);
    let mut base: Option<&str> = None;
    for declarator in parts(left, b',') {
        let declarator = declarator.trim();
        let array = declarator.ends_with(']');
        let named = declarator.split('[').next().unwrap_or("");
        let from = named
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map_or(0, |at| at + 1);
        let (before, name) = named.split_at(from);
        if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
            return;
        }
        let spelled = match base {
            None => {
                let ty = before.trim_end_matches(['*', '&', ' ']);
                if !names_a_type(ty) {
                    return;
                }
                base = Some(ty);
                before.to_owned()
            }
            Some(_) if before.contains(|c| c != '*' && c != ' ') => return,
            Some(base) => format!("{base} {before}"),
        };
        let ty = (!array).then(|| plain(&spelled));
        out.entry(name.to_owned())
            .and_modify(|known| {
                if *known != ty {
                    *known = None;
                }
            })
            .or_insert(ty);
    }
}

/// Whether `text` may be a type: `uint64_t`, `const struct A<B, C>`; not
/// `return`, `v1 *`'s `v1 + 2` or `(uint64_t)`.
fn names_a_type(text: &str) -> bool {
    let mut rest = text.trim();
    while let Some(after) = ["const ", "volatile ", "unsigned ", "signed "]
        .iter()
        .find_map(|word| rest.strip_prefix(word))
    {
        rest = after.trim_start();
    }
    if ["struct ", "union ", "enum ", "class "]
        .iter()
        .any(|tag| rest.starts_with(tag))
    {
        return true;
    }
    !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':'))
        && !matches!(
            rest,
            "return" | "goto" | "else" | "do" | "case" | "break" | "continue" | "throw" | "delete"
        )
}

/// `text` at each `mark` that is in no bracket.
fn parts(text: &str, mark: u8) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut open, mut from) = (Vec::new(), 0);
    let bytes = text.as_bytes();
    for (at, &byte) in bytes.iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => open.push(byte),
            b')' | b']' | b'}' => {
                open.pop();
            }
            // A template's arguments, not a comparison.
            b'<' if at > 0 && bytes[at - 1] != b' ' => open.push(byte),
            b'>' if open.last() == Some(&b'<') && bytes[at - 1] != b'-' => {
                open.pop();
            }
            _ if byte == mark && open.is_empty() => {
                out.push(&text[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    out.push(&text[from..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_an_integer_where_the_whole_is_converted_to_one() {
        for (value, whole) in [
            ("(uint64_t)&frame.obj_28", true),
            ("(uint64_t)f(a, b + 1)", true),
            ("(uint64_t)main /* inferred function start */", true),
            ("(uint64_t)\"a \\\" + b\"", true),
            ("(int64_t)*(int32_t*)(rcx + 8)", true),
            ("(uint64_t)d + 8", false),
            ("(uint64_t)c ? d : t", false),
            ("(uint32_t)n", false),
            ("(struct Two *)(uint64_t)n", false),
            ("d", false),
        ] {
            assert_eq!(is_converted_whole(value), whole, "{value}");
        }
    }

    #[test]
    fn each_name_has_the_type_its_declaration_gives_it() {
        let text = "struct s_1 {\n\
            \x20   uint64_t field_0;\n\
            };\n\
            int f(struct Two *d, const struct Tag *const this, struct Held &h, int n) {\n\
            \x20   int32_t v1, *v2; struct Map<int, struct Two *> *v3;\n\
            \x20   extern struct Tag *head;\n\
            \x20   uint8_t bytes[4];\n\
            \x20   struct Two *v4 = mkp(d, 1); /* struct Tag *v9 */\n\
            \x20   for (int64_t i = 0; i < n; i = i + 1) {\n\
            \x20       v1 = i < 3 ? v1 : n;\n\
            \x20       if (n > 2) return v5;\n\
            \x20   }\n\
            \x20   uint64_t v6 = 1;\n\
            \x20   struct Tag *v6 = 0;\n\
            }";
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let types = declared_types(&lines);
        for (name, ty) in [
            ("d", Some("struct Two*")),
            ("this", Some("const struct Tag*")),
            ("h", Some("struct Held &")),
            ("n", Some("int")),
            ("v1", Some("int32_t")),
            ("v2", Some("int32_t*")),
            ("v3", Some("struct Map<int, struct Two*>*")),
            ("head", Some("struct Tag*")),
            ("bytes", None),
            ("v4", Some("struct Two*")),
            ("i", Some("int64_t")),
            // Declared as two things.
            ("v6", None),
        ] {
            assert_eq!(types.get(name).map(Option::as_deref), Some(ty), "{name}");
        }
        for name in ["field_0", "v5", "v9"] {
            assert_eq!(types.get(name), None, "{name}");
        }
    }
}
