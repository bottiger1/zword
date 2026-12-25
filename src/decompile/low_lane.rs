//! A register of which the text only ever reads the number in its low lane.
//!
//! The code changes the sign of a number in every lane, and keeps the
//! register for a caller that may read them all. A prototype that returns a
//! `float` says that none does: the text then takes the low lane out at each
//! read, and no lane above it reaches anything. The variable is that number.

use super::guesses::{closing, code_ranges, identifier_places};
use std::ops::Range;

/// The spellings of one kind of number in a register.
struct Lane {
    ty: &'static str,
    /// What a number is written into the register as, before the number.
    put: &'static str,
    /// The changed signs of the register, behind what holds it.
    minus: &'static str,
    /// The number read, around the register's name.
    reads: [(&'static str, &'static str); 2],
}

const LANES: [Lane; 2] = [
    Lane {
        ty: "float",
        put: "(uint128_t)__float_bits(",
        minus: " ^ (uint128_t)_mm_set1_ps(-0.0f)",
        reads: [("_mm_cvtss_f32((__m128)", ")"), ("__float_from_bits(", ")")],
    },
    Lane {
        ty: "double",
        put: "(uint128_t)__double_bits(",
        minus: " ^ (uint128_t)_mm_set1_pd(-0.0)",
        reads: [
            ("_mm_cvtsd_f64((__m128d)", ")"),
            ("__double_from_bits(", ")"),
        ],
    },
];

const WIDE: &str = "uint128_t ";

struct Edit {
    line: usize,
    range: Range<usize>,
    text: String,
}

/// Declares each `uint128_t` variable of the whole function `lines` that
/// only holds one number, and of which only that number is read, as the
/// `float` or `double` it is.
pub(super) fn numbers(lines: &mut Vec<String>) {
    let mut names = Vec::new();
    for line in lines.iter().filter(|line| line.starts_with("    ")) {
        if let Some(rest) = line.trim_start().strip_prefix(WIDE) {
            let declared = rest.split([' ', ';']).next().unwrap_or("");
            match rest.strip_suffix(';').filter(|list| !list.contains('=')) {
                Some(list) => names.extend(list.split(", ").map(str::to_owned)),
                None => names.push(declared.to_owned()),
            }
        }
    }
    for name in names {
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            continue;
        }
        let found = LANES
            .iter()
            .find_map(|lane| Some((lane, edits(lines, &name, lane)?)));
        if let Some((lane, mut edits)) = found {
            edits.sort_by_key(|edit| (edit.line, edit.range.start));
            for edit in edits.iter().rev() {
                lines[edit.line].replace_range(edit.range.clone(), &edit.text);
            }
            declare(lines, &name, lane.ty);
        }
    }
}

/// What makes `name` the number of `lane` everywhere; `None` where something
/// reads or writes more of it. A declaration without a value is left as it is.
fn edits(lines: &[String], name: &str, lane: &Lane) -> Option<Vec<Edit>> {
    let mut edits = Vec::new();
    let (mut written, mut read) = (false, false);
    for (index, line) in lines.iter().enumerate() {
        if !line.contains(name) || line.starts_with("//") {
            continue;
        }
        let ranges = code_ranges(line);
        let mut whole = |range: Range<usize>, text: &str| {
            edits.push(Edit {
                line: index,
                range,
                text: text.to_owned(),
            })
        };
        // The name inside its own assignment, which the assignment replaces.
        let mut own = None;
        for at in identifier_places(line, name, &ranges) {
            let end = at + name.len();
            if own == Some(at) {
                continue;
            }
            if line.trim_start().starts_with(WIDE) && !line.contains(" = ") {
                continue;
            }
            if line[end..].starts_with(" = ") && statement(line, at) {
                let value = end + " = ".len();
                let last = line.strip_suffix(';')?.len();
                if line[..at].ends_with(WIDE) {
                    whole(at - WIDE.len()..at, &format!("{} ", lane.ty));
                }
                let rest = &line[value..last];
                if rest.starts_with(lane.put) {
                    let open = value + lane.put.len() - 1;
                    let close = closing(line, open, &ranges)?;
                    let minus = flipped(&line[close + 1..last], lane)?;
                    let number = &line[open + 1..close];
                    let (before, after) = match (minus, one_value(number)) {
                        (false, _) => ("", ""),
                        (true, true) => ("-", ""),
                        (true, false) => ("-(", ")"),
                    };
                    whole(value..open + 1, before);
                    whole(close..last, after);
                } else if rest.starts_with(name) && flipped(&rest[name.len()..], lane)? {
                    own = Some(value);
                    whole(value..value, "-");
                    whole(value + name.len()..last, "");
                } else {
                    return None;
                }
                written = true;
                continue;
            }
            let (open, close) = lane.reads.iter().find(|(open, close)| {
                line[..at].ends_with(open)
                    && line[end..].starts_with(close)
                    // The end of no longer name.
                    && !line[..at - open.len()]
                        .ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            })?;
            whole(at - open.len()..at, "");
            whole(end..end + close.len(), "");
            read = true;
        }
    }
    (written && read).then_some(edits)
}

/// Whether `rest`, what follows a value to the end of its statement, is
/// nothing (`false`) or the change of its sign (`true`), with the note of
/// where the mask is.
fn flipped(rest: &str, lane: &Lane) -> Option<bool> {
    if rest.is_empty() {
        return Some(false);
    }
    let note = rest.strip_prefix(lane.minus)?;
    let place = note
        .strip_prefix(" /* 0x")
        .and_then(|note| note.strip_suffix(" */"));
    (note.is_empty() || place.is_some_and(|place| place.bytes().all(|b| b.is_ascii_hexdigit())))
        .then_some(true)
}

/// Whether a statement starts at `at` or, before it, the declaration of what
/// it assigns.
fn statement(line: &str, at: usize) -> bool {
    let before = line[..at].strip_suffix(WIDE).unwrap_or(&line[..at]);
    let before = before.trim_start();
    if before.is_empty() || before == "else " {
        return true;
    }
    let Some(open) = (before.starts_with("if (")).then_some("if ".len()) else {
        return false;
    };
    let ranges = code_ranges(before);
    closing(before, open, &ranges).is_some_and(|close| &before[close + 1..] == " ")
}

/// Whether a `-` before `number` is the sign of all of it: a name, a number
/// without a sign, or one call.
fn one_value(number: &str) -> bool {
    let ranges = code_ranges(number);
    let word = |text: &str| {
        text.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
    };
    match number.find('(') {
        Some(open) => {
            word(&number[..open]) && closing(number, open, &ranges) == Some(number.len() - 1)
        }
        None => word(number),
    }
}

/// Moves `name` from the list of `uint128_t` variables that declares it to
/// that of the variables of type `ty`.
fn declare(lines: &mut Vec<String>, name: &str, ty: &str) {
    let listed = |line: &str, ty: &str| -> Option<Vec<String>> {
        let list = line.trim_start().strip_prefix(ty)?.strip_suffix(';')?;
        (!list.contains(['=', '(', '[', '*', '&', '{']))
            .then(|| list.split(", ").map(str::to_owned).collect())
    };
    let ty = format!("{ty} ");
    let Some((at, mut wide)) = lines.iter().enumerate().find_map(|(at, line)| {
        let list = listed(line, WIDE)?;
        list.iter().any(|known| known == name).then_some((at, list))
    }) else {
        return;
    };
    let indent = " ".repeat(lines[at].len() - lines[at].trim_start().len());
    let line = |ty: &str, list: &[String]| format!("{indent}{ty}{};", list.join(", "));
    wide.retain(|known| known != name);
    let next = at + 1;
    match lines.get(next).and_then(|line| listed(line, &ty)) {
        Some(mut list) => {
            list.push(name.to_owned());
            lines[next] = line(&ty, &list);
        }
        None => lines.insert(next, line(&ty, &[name.to_owned()])),
    }
    match wide.is_empty() {
        true => {
            lines.remove(at);
        }
        false => lines[at] = line(WIDE, &wide),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> String {
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        numbers(&mut lines);
        lines.join("\n")
    }

    #[test]
    fn a_register_read_for_its_low_number_alone_is_that_number() {
        assert_eq!(
            shown(
                "float f(float *p, int n) {
    uint128_t v1, v2;
    float v3;
    uint128_t v4 = (uint128_t)__double_bits(1.0);
    v1 = (uint128_t)__float_bits(p[0] * p[1]);
    if (n < 0) v1 = v1 ^ (uint128_t)_mm_set1_ps(-0.0f) /* 0x1000 */;
    else v1 = (uint128_t)__float_bits(sqrtf(p[2])) ^ (uint128_t)_mm_set1_ps(-0.0f);
    v2 = (uint128_t)__float_bits(p[0] + 1.0f) ^ (uint128_t)_mm_set1_ps(-0.0f);
    v3 = _mm_cvtss_f32((__m128)v1) * 2.0f;
    use(_mm_cvtsd_f64((__m128d)v4), v3, _mm_cvtss_f32((__m128)v2));
    return __float_from_bits(v1);
}"
            ),
            "float f(float *p, int n) {
    float v3, v1, v2;
    double v4 = 1.0;
    v1 = p[0] * p[1];
    if (n < 0) v1 = -v1;
    else v1 = -sqrtf(p[2]);
    v2 = -(p[0] + 1.0f);
    v3 = v1 * 2.0f;
    use(v4, v3, v2);
    return v1;
}"
        );
    }

    /// The register whole, a lane of another width, a mask of another width
    /// or in one lane, the address, and a value no number is written as.
    #[test]
    fn a_register_with_another_use_stays_one() {
        for other in [
            "return v1;",
            "store(v1);",
            "store(&v1);",
            "return _mm_cvtsd_f64((__m128d)v1);",
            "return my__float_from_bits(v1);",
            "v2 = _mm_cvtss_f32((__m128)(v1 >> 0x20));",
            "v1 = v1 ^ (uint128_t)_mm_set1_pd(-0.0);",
            "v1 = v1 ^ (uint128_t)_mm_set_ss(-0.0f);",
            "v1 = v2;",
            "v1 = (uint128_t)__float_bits(a) | v2;",
        ] {
            let text = format!(
                "float f(float a) {{
    uint128_t v1;
    v1 = (uint128_t)__float_bits(a);
    {other}
    return __float_from_bits(v1);
}}"
            );
            assert_eq!(shown(&text), text);
        }
    }
}
