//! Whose frame an address in the text of a part is in (`--readable`).
//!
//! The text of a part that jumps to another function may go on with that
//! function's code, and both may write `rsp + 0x20`, each for its own frame.
//! Which of the two a line is made of is known by its instructions, in the
//! text before the guesses. The guesses rewrite and join lines, and two lines
//! may read the same after them. So the text says nothing here: each address
//! takes along what is known of it, from the text before a pass to the one
//! behind it ([`follow`]). Where that is not certain it counts as the other
//! function's.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::line_trace::hunks;
use super::stack_objects::{Kind, occurrences, without_comments};

/// `rsp + 0x20`, and with the constants added to it in its expression.
pub(crate) type Place = (i64, i64);

/// The places a line names, and whether each is surely in the owner's frame.
pub(crate) type Places = BTreeMap<Place, bool>;

/// A line as [`follow`] compares it.
struct Line {
    text: String,
    places: Vec<Place>,
    /// An address is a value here, which another line may add to.
    value: bool,
    /// It opens, closes or leaves a block, or has a condition.
    structure: bool,
    indent: usize,
}

impl Line {
    fn of(line: &str) -> Self {
        let text = line.trim().to_owned();
        let (mut places, mut value) = (Vec::new(), false);
        if text.contains("rsp") && !text.starts_with("//") {
            let code = without_comments(&text);
            let mut found = Vec::new();
            occurrences(0, &code, &mut found);
            for occurrence in found {
                let reach = match occurrence.kind {
                    Kind::Access { .. } => occurrence.offset,
                    Kind::Address {
                        argument, reach, ..
                    } => {
                        value |= !argument;
                        reach
                    }
                    Kind::Register { reach } => {
                        // `*(uint32_t*)rsp = 1;` writes the slot.
                        value |= !code[..occurrence.span.start].ends_with("*)");
                        reach
                    }
                };
                places.push((occurrence.offset, reach));
            }
        }
        let heads = [
            "if (",
            "do ",
            "goto ",
            "case ",
            "return",
            "break;",
            "continue;",
        ];
        let structure = !text.starts_with("//")
            && (text.contains(['{', '}'])
                || text.ends_with(':')
                || heads.iter().any(|head| text.starts_with(head)));
        Self {
            text,
            places,
            value,
            structure,
            indent: line.len() - line.trim_start().len(),
        }
    }

    /// Whether a pass may have made `after` of this line in its place.
    fn becomes(&self, after: &Self) -> bool {
        self.places == after.places
            && self.structure == after.structure
            && (!self.structure || unnumbered(&self.text) == unnumbered(&after.text))
    }
}

/// `text` with `v` for each of `v1`, `v2`, without comments.
fn unnumbered(text: &str) -> String {
    let text = without_comments(text);
    let mut made = String::with_capacity(text.len());
    let (mut before, mut number) = (' ', false);
    for next in text.chars() {
        if number && next.is_ascii_digit() {
            continue;
        }
        number = next == 'v' && !before.is_ascii_alphanumeric() && before != '_';
        made.push(next);
        before = next;
    }
    made
}

/// The lines of the blocks that the lines `changed` open, close or leave, with
/// the other arms of a condition: a pass that changed these may have moved
/// what is in them.
fn blocks(lines: &[Line], changed: impl Iterator<Item = usize>) -> Vec<bool> {
    let mut within = vec![false; lines.len()];
    for at in changed {
        let inside = |line: &&Line| {
            line.indent > lines[at].indent
                || line.indent == lines[at].indent && line.structure
                || line.text.ends_with(':')
        };
        let above = lines[..at].iter().rev().take_while(inside).count();
        let below = lines[at + 1..].iter().take_while(inside).count();
        within[at - above..=at + below].fill(true);
    }
    within
}

/// The places each line of the last of `texts` names, where `texts` are the
/// first text and what each pass made of it, and `first` tells which lines of
/// the first are made of the owner's instructions alone.
///
/// An address keeps what is known of it where the pass left all blocks and
/// all lines with such an address in their order. Elsewhere it does in a line
/// that did not change, where both texts have it once, or where no line like
/// it is in a block the pass changed and the lines with an address that did
/// change kept their order. Any other line, and an unchanged one where a
/// changed line may have taken its place, has an address of the owner only
/// where all lines before the pass that name the place do.
pub(crate) fn follow(texts: &[Vec<String>], first: &[bool]) -> Vec<Places> {
    let Some(start) = texts.first() else {
        return Vec::new();
    };
    let mut old: Vec<Line> = start.iter().map(|line| Line::of(line)).collect();
    let mut known: Vec<Places> = (old.iter().enumerate())
        .map(|(at, line)| {
            let own = first.get(at).copied().unwrap_or(false);
            line.places.iter().map(|&place| (place, own)).collect()
        })
        .collect();
    for (before, after) in texts.iter().zip(&texts[1..]) {
        let new: Vec<Line> = after.iter().map(|line| Line::of(line)).collect();
        known = step(before, after, &old, &new, &known);
        old = new;
    }
    known
}

fn step(
    before: &[String],
    after: &[String],
    old: &[Line],
    new: &[Line],
    known: &[Places],
) -> Vec<Places> {
    let mut from: Vec<Option<usize>> = vec![None; new.len()];
    let hunks = hunks(before, after, |old, new| from[new] = Some(old));
    let kept = |lines: &[Line], run: std::ops::Range<usize>| -> Vec<usize> {
        let kept = |at: &usize| lines[*at].structure || !lines[*at].places.is_empty();
        run.filter(kept).collect()
    };
    let pairs: Vec<(Vec<usize>, Vec<usize>)> = (hunks.iter())
        .map(|(gone, made)| (kept(old, gone.clone()), kept(new, made.clone())))
        .collect();
    let in_place = pairs.iter().all(|(gone, made)| {
        gone.len() == made.len() && (gone.iter().zip(made)).all(|(&a, &b)| old[a].becomes(&new[b]))
    });
    if in_place {
        for (gone, made) in pairs {
            for (gone, made) in gone.into_iter().zip(made) {
                from[made] = Some(gone);
            }
        }
        return (from.into_iter().zip(new))
            .map(|(from, line)| match from {
                Some(from) => known[from].clone(),
                None => line.places.iter().map(|&place| (place, false)).collect(),
            })
            .collect();
    }
    // Equal lines are where they were, but in blocks that changed.
    let named = |lines: &[Line], run: &[usize]| -> Vec<usize> {
        let named = |at: &usize| !lines[*at].places.is_empty();
        run.iter().copied().filter(named).collect()
    };
    let in_order = pairs.iter().all(|(gone, made)| {
        let (gone, made) = (named(old, gone), named(new, made));
        gone.len() == made.len() && (gone.iter().zip(&made)).all(|(&a, &b)| old[a].becomes(&new[b]))
    });
    let mut moved: HashSet<&str> = HashSet::new();
    for (lines, changed) in [
        (
            old,
            pairs.iter().flat_map(|pair| &pair.0).collect::<Vec<_>>(),
        ),
        (new, pairs.iter().flat_map(|pair| &pair.1).collect()),
    ] {
        let structure = changed
            .into_iter()
            .copied()
            .filter(|&at| lines[at].structure);
        let within = blocks(lines, structure);
        moved.extend(
            (lines.iter().zip(within))
                .filter_map(|(line, within)| within.then_some(line.text.as_str())),
        );
    }
    let mut all = Places::new();
    for (&place, &own) in known.iter().flatten() {
        *all.entry(place).or_insert(true) &= own;
    }
    // An address of the other function in a variable, which the pass may have
    // written out with a constant added to it.
    let value = (old.iter().zip(known)).any(|(line, known)| line.value && !all_own(known));
    let count = |lines: &[Line]| {
        let mut count: HashMap<Place, usize> = HashMap::new();
        for &place in lines.iter().flat_map(|line| &line.places) {
            *count.entry(place).or_default() += 1;
        }
        count
    };
    let (had, has) = (count(old), count(new));
    let less = |place: &Place| has.get(place) < had.get(place);
    let mut texts: HashMap<&str, (usize, usize)> = HashMap::new();
    for line in old.iter().filter(|line| !line.places.is_empty()) {
        texts.entry(&line.text).or_default().0 += 1;
    }
    for line in new.iter().filter(|line| !line.places.is_empty()) {
        texts.entry(&line.text).or_default().1 += 1;
    }
    (from.into_iter().zip(new))
        .map(|(from, line)| {
            let text = line.text.as_str();
            let once = texts.get(text) == Some(&(1, 1));
            let sure = once || in_order && !moved.contains(text);
            let from = from.filter(|_| sure).map(|from| &known[from]);
            (line.places.iter())
                .map(|&place| {
                    let all = all.get(&place).copied().unwrap_or(false);
                    let own = match from.and_then(|known| known.get(&place)) {
                        Some(&own) => own && (all || !less(&place)),
                        None => all && !value,
                    };
                    (place, own)
                })
                .collect()
        })
        .collect()
}

fn all_own(places: &Places) -> bool {
    places.values().all(|own| *own)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &str) -> Vec<String> {
        lines.lines().map(str::to_owned).collect()
    }

    /// Whether each line of the last of `texts` with `rsp` has only addresses
    /// of the owner, where lines of the first that end in `// own` do.
    fn own(texts: &[&str]) -> Vec<bool> {
        let first: Vec<bool> = (texts[0].lines())
            .map(|line| line.ends_with("// own"))
            .collect();
        let texts: Vec<Vec<String>> = (texts.iter())
            .map(|lines| text(&lines.replace(" // own", "")))
            .collect();
        (follow(&texts, &first).iter())
            .filter(|places| !places.is_empty())
            .map(all_own)
            .collect()
    }

    const TWO: &str = "if (v5 & 2) {\n\
                       \x20   *(float*)(rsp + 0x20) = v6; // own\n\
                       }\n\
                       float v7 = v6 + v2;\n\
                       *(float*)(rsp + 0x20) = v7;";

    #[test]
    fn a_line_that_reads_like_the_owners_after_a_pass_is_not_the_owners() {
        // `v7` is joined with `v6`: the same lines in the same blocks.
        let joined = TWO.replace("float v7 =", "v6 =").replace("v7", "v6");
        assert_eq!(own(&[TWO, &joined]), [true, false]);
        // Then a pass that changes the blocks: which of the two equal lines
        // went where is not known.
        let after = joined.replace("}\n", "} else {\n    f();\n}\n");
        assert_eq!(own(&[TWO, &joined, &after]), [false, false]);
        // It is where the blocks are others.
        let choice = "if (v1) {\n    v3 = 1;\n} else {\n    v3 = 2;\n}\nv4 = v3;\n";
        let (two, joined) = (format!("{choice}{TWO}"), format!("{choice}{joined}"));
        let after = joined.replace(choice, "v4 = v1 ? 1 : 2;\n");
        assert_eq!(own(&[&two, &joined, &after]), [true, false]);
        // And where the two lines read differently.
        let after = TWO.replace("}\n", "} else {\n    f();\n}\n");
        assert_eq!(own(&[TWO, &after]), [true, false]);
    }

    #[test]
    fn a_line_of_the_owner_a_pass_rewrites_stays_the_owners() {
        let old = "v1 = f(rsp + 0x20, rdx); // own\ng(rsp + 0x20);\nv2 = 1;";
        let new = "v1 = f(rsp + 0x20);\ng(rsp + 0x20);";
        assert_eq!(own(&[old, new]), [true, false]);
    }

    #[test]
    fn the_arms_of_a_condition_turned_round_are_not_taken_for_each_other() {
        let old = "if (v1 != 0) {\n\
                   \x20   *(uint32_t*)(rsp + 8) = v2; // own\n\
                   } else {\n\
                   \x20   *(uint32_t*)(rsp + 8) = v3;\n\
                   }";
        let new = old.replace("v2; // own", "v4;").replace("v3", "v2");
        let new = new.replace("v4", "v3").replace("!=", "==");
        assert_eq!(own(&[old, &new]), [false, false]);
        // Nor where both arms read the same and only the condition changes.
        let same = old.replace("v3", "v2");
        let new = same.replace("// own", "").replace("!=", "==");
        assert_eq!(own(&[&same, &new]), [false, false]);
    }

    #[test]
    fn a_line_in_the_place_of_one_that_went_is_not_the_owners() {
        let old = "v1 = *(uint32_t*)(rsp + 8); // own\nf();\nv2 = *(uint32_t*)(rsp + 8);";
        assert_eq!(own(&[old, "f();\nv1 = *(uint32_t*)(rsp + 8);"]), [false]);
        assert_eq!(own(&[old, "v1 = *(uint32_t*)(rsp + 8);\nf();"]), [false]);
    }

    #[test]
    fn an_address_written_out_with_a_constant_is_not_the_owners() {
        let old =
            "*(uint32_t*)(rsp + 0x28) = 1; // own\nv1 = rsp + 0x20;\n*(uint32_t*)(v1 + 8) = 2;";
        let new = "*(uint32_t*)(rsp + 0x28) = 1;\n*(uint32_t*)(rsp + 0x28) = 2;";
        assert_eq!(own(&[old, new]), [true, false]);
    }

    /// A line of both functions' instructions.
    #[test]
    fn a_line_split_in_two_keeps_what_was_known_of_it() {
        let old = "*(uint32_t*)(rsp + 8) = 1; // own\nif (v1) f(rsp + 8);";
        let new = "*(uint32_t*)(rsp + 8) = 1;\nif (v1) {\n    f(rsp + 8);\n}";
        assert_eq!(own(&[old, new]), [true, false]);
        let both = format!("{old} // own");
        assert_eq!(own(&[&both, new]), [true, true]);
    }
}
