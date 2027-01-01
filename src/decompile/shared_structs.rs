//! Structures of one function in the readable view: those with the same body
//! are written once, those the text does not name are left out.
//!
//! The printer lays out a structure for each group of pointers. Where such a
//! pointer has got a loaded type, nothing may name its structure any more.
//! Two groups read at the same offsets give two definitions that differ in
//! the name alone. The first one the text names stays, under its own name,
//! and stands for the others. A comment above it says so: the same accesses
//! are no proof of one class.
//!
//! Other passes ask which structure a pointer has, so this one runs behind
//! them. It only takes structures the printer laid out, and none a loaded
//! type has the name of: a user may have saved one as it was printed, and
//! named its members.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use serde_json::Value;

use super::guesses::ident_byte;
use super::scan::Scan;

/// Leaves out the structures `lines` defines and does not name, and writes
/// those with one body once. Returns the names another structure stands for,
/// each with that one's. `used` are the loaded types the text shows.
pub(super) fn apply(lines: &mut Vec<String>, used: &[String]) -> HashMap<String, String> {
    let mut gone: HashMap<String, String> = HashMap::new();
    let mut structures = structures(lines);
    structures.retain(|(name, _)| {
        !used
            .iter()
            .any(|used| used.strip_prefix("struct ").unwrap_or(used) == name)
    });
    let named = named(lines, &structures);
    for index in (0..structures.len()).rev() {
        if !named[index] {
            leave_out(lines, &mut structures, index);
        }
    }
    let mut groups = vec![1usize; structures.len()];
    // What points to one of two structures gets the same body as what points
    // to the other when they have become one.
    loop {
        let mut first: HashMap<String, usize> = HashMap::new();
        let mut again: Vec<(usize, usize)> = Vec::new();
        for (index, (_, range)) in structures.iter().enumerate() {
            let body = lines[range.start + 1..range.end].join("\n");
            let kept = *first.entry(body).or_insert(index);
            if kept != index {
                again.push((kept, index));
            }
        }
        if again.is_empty() {
            break;
        }
        let mut names: HashMap<String, String> = HashMap::new();
        for &(kept, index) in &again {
            groups[kept] += groups[index];
            names.insert(structures[index].0.clone(), structures[kept].0.clone());
        }
        for &(_, index) in again.iter().rev() {
            leave_out(lines, &mut structures, index);
            groups.remove(index);
        }
        for line in lines.iter_mut() {
            rename(line, &names);
        }
        for name in gone.values_mut() {
            if let Some(kept) = names.get(name) {
                name.clone_from(kept);
            }
        }
        gone.extend(names);
    }
    for ((_, range), count) in structures.iter().zip(&groups).rev() {
        if *count > 1 {
            let note = format!(
                "// {count} groups of pointers are accessed by this layout; that does not prove one class"
            );
            lines.insert(range.start, note);
        }
    }
    gone
}

/// Takes a definition out of the text and of the list.
fn leave_out(lines: &mut Vec<String>, structures: &mut Vec<(String, Range<usize>)>, index: usize) {
    let (_, range) = structures.remove(index);
    lines.drain(range.clone());
    for (_, later) in &mut structures[index..] {
        *later = later.start - range.len()..later.end - range.len();
    }
}

/// Which of `structures` the text names outside of their definitions, in its
/// comments and literals too, or in the definition of one it names.
fn named(lines: &[String], structures: &[(String, Range<usize>)]) -> Vec<bool> {
    let index: HashMap<&str, usize> = structures
        .iter()
        .enumerate()
        .map(|(index, (name, _))| (name.as_str(), index))
        .collect();
    let within = |lines: &[String]| -> HashSet<usize> {
        (lines.iter())
            .filter(|line| line.contains("s_"))
            .flat_map(|line| words(line).filter_map(|word| index.get(&line[word]).copied()))
            .collect()
    };
    let mut open: Vec<usize> = Vec::new();
    let mut at = 0;
    for (_, range) in structures {
        open.extend(within(&lines[at..range.start]));
        at = range.end;
    }
    open.extend(within(&lines[at..]));
    let mut named = vec![false; structures.len()];
    while let Some(index) = open.pop() {
        if !std::mem::replace(&mut named[index], true) {
            let range = &structures[index].1;
            open.extend(within(&lines[range.start + 1..range.end]));
        }
    }
    named
}

/// The words of `text`: names, numbers and keywords.
fn words(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let bytes = text.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < bytes.len() && !ident_byte(bytes[at]) {
            at += 1;
        }
        let start = at;
        while at < bytes.len() && ident_byte(bytes[at]) {
            at += 1;
        }
        (start < at).then_some(start..at)
    })
}

/// The structures of the text that hold nothing but what the printer lays
/// out, each with the lines of its definition: above the function, and above
/// a routine printed behind it.
fn structures(lines: &[String]) -> Vec<(String, Range<usize>)> {
    let mut out: Vec<(String, Range<usize>)> = Vec::new();
    // Two definitions of one name are not told apart by it.
    let mut defined: HashMap<String, usize> = HashMap::new();
    let mut at = 0;
    while at < lines.len() {
        if let Some(name) = lines[at]
            .strip_prefix("struct ")
            .and_then(|rest| rest.strip_suffix(" {"))
            .filter(|name| inferred(name))
            && let Some(close) = (at..lines.len()).find(|&line| lines[line] == "};")
        {
            *defined.entry(name.to_owned()).or_default() += 1;
            if lines[at + 1..close].iter().all(|line| member(line)) {
                out.push((name.to_owned(), at..close + 1));
            }
            at = close;
        }
        at += 1;
    }
    out.retain(|(name, _)| defined[name] == 1);
    out
}

/// Whether `name` is `s_<entry>_<n>`.
pub(crate) fn inferred(name: &str) -> bool {
    name.strip_prefix("s_")
        .and_then(|rest| rest.split_once('_'))
        .is_some_and(|(entry, number)| {
            hex(entry) && !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn hex(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whether `line` is a member as the printer writes it, `uint32_t field_8;`.
fn member(line: &str) -> bool {
    let Some((ty, name)) = line
        .trim()
        .strip_suffix(';')
        .and_then(|member| member.rsplit_once(' '))
    else {
        return false;
    };
    if let Some(name) = name.strip_prefix('*') {
        return name.strip_prefix("field_").is_some_and(hex)
            && ty.strip_prefix("struct ").is_some_and(inferred);
    }
    let padding = || {
        let (offset, size) = name.strip_prefix("pad_")?.split_once('[')?;
        let size = size.strip_suffix(']')?;
        Some(ty == "uint8_t" && hex(offset) && hex(size.strip_prefix("0x").unwrap_or(size)))
    };
    name.strip_prefix("field_").is_some_and(hex)
        && matches!(
            ty,
            "uint8_t" | "uint16_t" | "uint32_t" | "uint64_t" | "float" | "double"
        )
        || padding().unwrap_or(false)
}

/// Gives `text` the names of `names`, in its comments too, but not in its
/// literals.
pub(super) fn rename(text: &mut String, names: &HashMap<String, String>) {
    if !text.contains("s_") {
        return;
    }
    let literals: Vec<Range<usize>> = Scan::of(text).literals().collect();
    let places: Vec<(Range<usize>, &String)> = words(text)
        .filter_map(|word| Some((word.clone(), names.get(&text[word])?)))
        .filter(|(word, _)| !literals.iter().any(|literal| literal.contains(&word.start)))
        .collect();
    for (place, name) in places.into_iter().rev() {
        text.replace_range(place, name);
    }
}

/// The same in the strings of `value`, the types an answer lists beside the
/// text.
pub(super) fn rename_in(value: &mut Value, names: &HashMap<String, String>) {
    match value {
        Value::String(text) => rename(text, names),
        Value::Array(items) => items.iter_mut().for_each(|item| rename_in(item, names)),
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|field| rename_in(field, names)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "// assumes: nothing
struct s_1000_1 {
    uint8_t pad_0[8];
    uint64_t field_8;
};
struct s_1000_2 {
    uint8_t pad_0[8];
    uint64_t field_8;
};
struct s_1000_3 {
    uint8_t pad_0[0x10];
    uint64_t field_10;
};
struct s_1000_4 {
    uint8_t pad_0[8];
    uint64_t field_8;
};
void f(struct s_1000_1 *rcx, struct s_1000_2 *rdx, struct s_1000_3 *r8) {
    struct s_1000_4 *v1 = (struct s_1000_4 *)g(rcx /* struct s_1000_2* */, \"s_1000_2\"); // é s_1000_4
    v1->field_8 = rdx->field_8 + xs_1000_2 + r8->field_10;
}";

    fn applied(text: &str) -> (String, HashMap<String, String>) {
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let gone = apply(&mut lines, &[]);
        (lines.join("\n"), gone)
    }

    #[test]
    fn structures_with_one_body_are_written_once() {
        let (text, gone) = applied(TEXT);
        assert_eq!(
            text,
            "// assumes: nothing
// 3 groups of pointers are accessed by this layout; that does not prove one class
struct s_1000_1 {
    uint8_t pad_0[8];
    uint64_t field_8;
};
struct s_1000_3 {
    uint8_t pad_0[0x10];
    uint64_t field_10;
};
void f(struct s_1000_1 *rcx, struct s_1000_1 *rdx, struct s_1000_3 *r8) {
    struct s_1000_1 *v1 = (struct s_1000_1 *)g(rcx /* struct s_1000_1* */, \"s_1000_2\"); // é s_1000_1
    v1->field_8 = rdx->field_8 + xs_1000_2 + r8->field_10;
}"
        );
        let mut json = serde_json::json!({"rows": [{"type": "struct s_1000_4 *", "name": "v1"}]});
        rename_in(&mut json, &gone);
        assert_eq!(json["rows"][0]["type"], "struct s_1000_1 *");
        assert_eq!(applied(&text).0, text);
    }

    #[test]
    fn any_difference_in_the_body_keeps_both() {
        let two = |one: &str, other: &str| {
            format!(
                "struct s_1000_1 {{\n{one}\n}};\nstruct s_1000_2 {{\n{other}\n}};
void f(struct s_1000_1 *rcx, struct s_1000_2 *rdx) {{\n}}"
            )
        };
        let base = "    uint8_t pad_0[8];\n    uint32_t field_8;";
        assert_ne!(applied(&two(base, base)).0, two(base, base));
        for other in [
            "    uint8_t pad_0[8];\n    float field_8;",
            "    uint8_t pad_0[8];\n    uint64_t field_8;",
            "    uint8_t pad_0[8];\n    struct s_1000_1 *field_8;",
            "    uint32_t field_0;\n    uint8_t pad_4[4];\n    uint32_t field_8;",
            "    uint8_t pad_0[8];\n    uint32_t field_8;\n    uint8_t pad_c[4];",
        ] {
            assert_eq!(applied(&two(base, other)).0, two(base, other));
        }
        // Not as the printer lays out: a name, a type or a comment given.
        for body in [
            "    uint8_t pad_0[8];\n    uint32_t count;",
            "    uint8_t pad_0[8];\n    Item *field_8;",
            "    uint8_t pad_0[8];\n    uint32_t field_8; /* count */",
        ] {
            assert_eq!(applied(&two(body, body)).0, two(body, body));
        }
        let own = two(
            "    struct s_1000_1 *field_0;",
            "    struct s_1000_2 *field_0;",
        );
        assert_eq!(applied(&own).0, own);
        let named = two(base, base).replace("s_1000_", "s_item_");
        assert_eq!(applied(&named).0, named);
    }

    #[test]
    fn a_structure_nothing_names_is_left_out() {
        let one =
            |number: u32, member: &str| format!("struct s_1000_{number} {{\n    {member};\n}};\n");
        let word = "uint64_t field_0";
        let body = |line: &str| format!("void f(struct Item *rcx) {{\n    {line}\n}}");
        let shown = |text: String| {
            let text = applied(&text).0;
            let left: Vec<u32> = (1..9)
                .filter(|number| text.contains(&format!("struct s_1000_{number} {{")))
                .collect();
            let groups = text.lines().find(|line| line.starts_with("// "));
            (left, groups.map(|line| line[3..4].to_owned()))
        };
        let three = one(1, word) + &one(2, word) + &one(3, word);
        // One group left has no comment; the first one named stands for all.
        for (line, left, groups) in [
            ("rcx->count = 1;", vec![], None),
            ("struct s_1000_2 *v1 = 0;", vec![2], None),
            (
                "g((struct s_1000_3 *)rcx, (struct s_1000_2 *)rcx);",
                vec![2],
                Some("2"),
            ),
            ("g(rcx /* struct s_1000_3* */);", vec![3], None),
            ("rcx->count = 1; // as s_1000_1", vec![1], None),
            ("g(\"s_1000_3\");", vec![3], None),
            ("g(xs_1000_3, s_1000_30);", vec![], None),
        ] {
            let groups = groups.map(str::to_owned);
            assert_eq!(shown(three.clone() + &body(line)), (left, groups), "{line}");
        }
        // Named by the definition of another: of one that is named, of one
        // that is not, of a ring of two, of itself, and of one with a member
        // the printer does not write.
        let to = |number: u32| format!("struct s_1000_{number} *field_0");
        let chain = one(1, &to(2)) + &one(2, &to(3)) + &one(3, word);
        assert_eq!(
            shown(chain.clone() + &body("struct s_1000_1 *v1 = 0;")).0,
            [1, 2, 3]
        );
        assert_eq!(
            shown(chain.clone() + &body("struct s_1000_2 *v1 = 0;")).0,
            [2, 3]
        );
        assert_eq!(shown(chain + &body("return;")).0, [0; 0]);
        let ring = one(1, &to(2)) + &one(2, &to(1)) + &one(3, &to(3));
        assert_eq!(shown(ring.clone() + &body("return;")).0, [0; 0]);
        assert_eq!(shown(ring + &body("struct s_1000_2 *v1 = 0;")).0, [1, 2]);
        let own = one(1, "struct s_1000_2 *next") + &one(2, word);
        assert_eq!(shown(own + &body("return;")).0, [1, 2]);
    }

    #[test]
    fn what_points_to_them_becomes_one_too() {
        let (text, gone) = applied(
            "struct s_1000_1 {
    struct s_1000_3 *field_0;
};
struct s_1000_2 {
    struct s_1000_4 *field_0;
};
struct s_1000_3 {
    uint64_t field_0;
};
struct s_1000_4 {
    uint64_t field_0;
};
void f(struct s_1000_1 *rcx, struct s_1000_2 *rdx) {
    struct s_1000_4 *v1 = rdx->field_0;
}",
        );
        assert_eq!(
            text,
            "// 2 groups of pointers are accessed by this layout; that does not prove one class
struct s_1000_1 {
    struct s_1000_3 *field_0;
};
// 2 groups of pointers are accessed by this layout; that does not prove one class
struct s_1000_3 {
    uint64_t field_0;
};
void f(struct s_1000_1 *rcx, struct s_1000_1 *rdx) {
    struct s_1000_3 *v1 = rdx->field_0;
}"
        );
        assert_eq!(gone["s_1000_2"], "s_1000_1");
        assert_eq!(gone["s_1000_4"], "s_1000_3");
    }

    #[test]
    fn a_routine_behind_the_function_uses_the_same_one() {
        let (text, _) = applied(
            "struct s_1000_1 {
    uint64_t field_0;
};
void f(struct s_1000_1 *rcx) {
}
struct s_2000_1 {
    uint64_t field_0;
};
void landing_pad_2000(struct s_2000_1 *rcx) {
    rcx->field_0 = 0;
}",
        );
        assert_eq!(
            text,
            "// 2 groups of pointers are accessed by this layout; that does not prove one class
struct s_1000_1 {
    uint64_t field_0;
};
void f(struct s_1000_1 *rcx) {
}
void landing_pad_2000(struct s_1000_1 *rcx) {
    rcx->field_0 = 0;
}"
        );
        let twice = "struct s_1000_1 {
    uint64_t field_0;
};
struct s_1000_1 {
    uint64_t field_0;
};";
        assert_eq!(applied(twice).0, twice);
    }

    #[test]
    fn a_loaded_type_of_the_name_keeps_it() {
        let shown = |used: &[&str]| {
            let mut answer = serde_json::json!({
                "pseudocode": TEXT.to_owned() + "\n",
                "types": {"types_used": used
                    .iter()
                    .map(|name| serde_json::json!({"name": name, "source": "declared"}))
                    .collect::<Vec<_>>()},
            });
            crate::decompile::guesses::apply_answer_framed(
                &mut answer,
                None,
                None,
                &[],
                &Default::default(),
                Default::default(),
                Default::default(),
            );
            let text = answer["pseudocode"].as_str().unwrap().to_owned();
            ["s_1000_1", "s_1000_2", "s_1000_4"].map(|name| {
                let used = text.matches(&format!("struct {name} *")).count();
                (text.contains(&format!("struct {name} {{")), used)
            })
        };
        let one = (true, 4);
        assert_eq!(shown(&[]), [one, (false, 0), (false, 0)]);
        assert_eq!(shown(&["struct s_1000_2"])[1], (true, 1));
        assert_eq!(shown(&["struct s_1000_2"])[2], (false, 0));
        assert_eq!(shown(&["s_1000_1"])[0], (true, 1));
        assert_eq!(shown(&["s_1000_1"])[2], (false, 0));
    }

    #[test]
    fn the_readable_view_does_it_and_its_types_follow() {
        let mut answer = serde_json::json!({
            "pseudocode": format!("struct s_1000_5 {{\n    uint64_t field_0;\n}};\n{TEXT}\n"),
            "types": {"substitutions": [{"was": "struct s_1000_2 *rdx"}]},
            "complete_text": true,
            "decompilation": {"library_types": {"inferred": [
                {"type": "struct s_1000_2 *"},
                {"type": "struct s_1000_5 *"},
            ]}},
        });
        crate::decompile::guesses::apply_answer_framed(
            &mut answer,
            None,
            None,
            &[],
            &Default::default(),
            Default::default(),
            Default::default(),
        );
        let text = answer["pseudocode"].as_str().unwrap();
        assert_eq!(text.matches("struct s_1000_1 {").count(), 1, "{text}");
        assert!(!text.contains("struct s_1000_2"), "{text}");
        let types = &answer["decompilation"]["library_types"];
        assert_eq!(types["inferred"][0]["type"], "struct s_1000_1 *");
        // Of one left out nothing takes the place.
        assert!(!text.contains("s_1000_5"), "{text}");
        assert_eq!(types["inferred"][1]["type"], "struct s_1000_5 *");
        // What the text without the types says.
        let was = &answer["types"]["substitutions"][0]["was"];
        assert_eq!(was, "struct s_1000_2 *rdx");
    }
}
