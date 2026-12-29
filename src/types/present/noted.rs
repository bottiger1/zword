//! The types read a text without the note `2nd to 5th argument?` of a call
//! through a pointer (`decompile::maybe_more`): it is no argument and no
//! register, and says nothing of the types. Afterwards it stands behind the
//! list again, with the places that list lacks. A call whose prototype has
//! all its parameters in registers takes no fifth argument: there it goes.
//! Where the list takes in every register of the comment the note stands in,
//! it gets a comment of its own.

use std::collections::BTreeSet;

use super::{LineEdit, listed_arguments};
use crate::decompile::SourceLine;
use crate::decompile::maybe_more::{self, Note};

/// `lines` without the notes; none where they have none.
pub(crate) fn cut(lines: &[SourceLine]) -> Option<Vec<SourceLine>> {
    if (lines.iter()).all(|line| maybe_more::notes(&line.text).is_empty()) {
        return None;
    }
    let cut = |line: &SourceLine| {
        let mut line = line.clone();
        let notes = maybe_more::notes(&line.text);
        if let Some(text) = maybe_more::cut(&line.text) {
            line.tokens.retain(|token| {
                !notes
                    .iter()
                    .any(|note| note.at.contains(&(token.start as usize)))
            });
            for token in &mut line.tokens {
                let at = token.start as usize;
                let before: usize = (notes.iter())
                    .filter(|note| note.at.end <= at)
                    .map(|note| note.at.len())
                    .sum();
                token.start -= before as u32;
            }
            line.text = text;
        }
        line
    };
    Some(lines.iter().map(cut).collect())
}

/// How many brackets open in `text` before the list at `after`: which call
/// of its line that is, whatever its names were changed to.
pub(super) fn nth(text: &str, after: usize) -> usize {
    text[..after].matches('(').count()
}

/// Turns `edits` of the line that [`cut`] left of `line` into edits of
/// `line`, and corrects its notes. `known` are the calls ([`nth`]) whose
/// prototype has all its parameters in registers.
pub(super) fn restore(line: &SourceLine, edits: &mut Vec<LineEdit>, known: &BTreeSet<usize>) {
    let notes = maybe_more::notes(&line.text);
    let Some(plain) = maybe_more::cut(&line.text) else {
        return;
    };
    let mut gone = 0;
    let mut said = Vec::new();
    for note in &notes {
        let at = note.at.start - gone;
        gone += note.at.len();
        let was = &line.text[note.at.clone()];
        let text = match again(&plain, at, note, was, edits, known) {
            // The comment it stood in goes.
            Some((text, Some(edit))) => {
                let edit = &mut edits[edit].text;
                let end = edit.strip_suffix("? */").map_or(edit.len(), str::len);
                edit.insert_str(end, &text);
                String::new()
            }
            Some((text, None)) => text,
            None => String::new(),
        };
        said.push((at, was, text));
    }
    // An insertion where a note was stands before it.
    let back = |at: usize, starts: bool| {
        (notes.iter().zip(&said))
            .filter(|(_, (from, ..))| *from < at || starts && *from == at)
            .fold(at, |back, (note, _)| back + note.at.len())
    };
    for edit in edits.iter_mut() {
        let covers = edit.start < edit.end;
        (edit.start, edit.end) = (back(edit.start, covers), back(edit.end, false));
    }
    for (note, (_, was, text)) in notes.iter().zip(&said) {
        let covered = |edit: &&mut LineEdit| {
            edit.start < edit.end && edit.start <= note.at.start && note.at.end <= edit.end
        };
        if edits.iter_mut().any(|edit| covered(&edit)) || was == text {
            continue;
        }
        let place = (edits.iter())
            .rposition(|edit| edit.end <= note.at.start)
            .map_or(0, |place| place + 1);
        edits.insert(
            place,
            LineEdit {
                start: note.at.start,
                end: note.at.end,
                text: text.clone(),
                kind: "argument",
                was: (*was).to_owned(),
            },
        );
    }
}

/// The note `was`, which stood at `at` of `plain`, once `edits` are made:
/// with the first place the list now lacks. An edit that replaces the end of
/// the comment it stands in is named: the note then stands at the end of what
/// that shows. None where the list has all the places registers pass, any
/// other edit covers its place, or the callee is `known`.
fn again(
    plain: &str,
    at: usize,
    note: &Note,
    was: &str,
    edits: &[LineEdit],
    known: &BTreeSet<usize>,
) -> Option<(String, Option<usize>)> {
    let list = |after: usize| super::argument_list(plain, after).map(|(_, close)| close);
    let after = (plain[..at].match_indices('('))
        .map(|(open, _)| open)
        .rfind(|&open| list(open).is_some_and(|close| close >= at))?;
    if known.contains(&nth(plain, after)) {
        return None;
    }
    let over =
        (edits.iter()).position(|edit| edit.start < edit.end && edit.start <= at && at < edit.end);
    if over.is_some_and(|over| plain.get(at..edits[over].end) != Some("? */")) {
        return None;
    }
    // The list up to the note, as it was and as it is shown: what stands
    // behind it (`rax=v1`) is no place.
    let end = if was.starts_with(", ") { "? */)" } else { ")" };
    let mut shown = String::new();
    let mut last = after;
    let before_it = (edits.iter().enumerate())
        .filter(|(index, edit)| edit.end > after && edit.end <= at || over == Some(*index));
    for (_, edit) in before_it {
        if edit.start < after {
            return None;
        }
        shown.push_str(plain.get(last..edit.start)?);
        shown.push_str(&edit.text);
        last = edit.end;
    }
    let listed = |text: String| listed_arguments(&text, 0).map(|(places, _)| places);
    let before = listed(format!("{}{end}", plain.get(after..at)?))?;
    let now = listed(match over {
        Some(_) => shown.clone() + ")",
        None => format!("{shown}{}{end}", plain.get(last..at)?),
    })?;
    let first = note.first + now - before.min(note.first - 1);
    let old = maybe_more::wording(note.first, note.last)?;
    let new = maybe_more::wording(first, note.last)?;
    Some(match over {
        Some(over) if edits[over].text.ends_with("? */") => (format!(", {new}"), Some(over)),
        Some(over) => (format!(" /* {new}? */"), Some(over)),
        None => (was.replace(&old, &new), None),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> SourceLine {
        SourceLine {
            text: text.to_owned(),
            source: None,
            call_sites: Vec::new(),
            stack_accesses: Vec::new(),
            tokens: Vec::new(),
            frame_store: None,
        }
    }

    /// `text` with `new` for each `old` in what is left of it without notes.
    fn shown(text: &str, changes: &[(&str, &str)], known: &[usize]) -> String {
        let line = line(text);
        let plain = maybe_more::cut(text).unwrap();
        let mut edits: Vec<LineEdit> = (changes.iter())
            .map(|(old, new)| {
                let start = plain.find(old).unwrap();
                let end = start + old.len();
                LineEdit {
                    start,
                    end,
                    text: (*new).to_owned(),
                    kind: "argument",
                    was: plain[start..end].to_owned(),
                }
            })
            .collect();
        restore(&line, &mut edits, &known.iter().copied().collect());
        super::super::edited_line(&line, &edits)
    }

    #[test]
    fn the_note_counts_from_the_list_the_types_give() {
        let text = "    (*v1)(a /* 2nd to 6th argument? */);";
        assert_eq!(shown(text, &[], &[]), text);
        assert_eq!(
            shown(text, &[("(*v1)", "s->five"), ("a", "s, b")], &[]),
            "    s->five(s, b /* 3rd to 6th argument? */);"
        );
        assert_eq!(
            shown(text, &[("a", "a, b, c, d")], &[]),
            "    (*v1)(a, b, c, d);"
        );
        let open = "    (*v1)(? /* 1st to 5th argument? */);";
        assert_eq!(
            shown(open, &[("?", "a, b")], &[]),
            "    (*v1)(a, b /* 3rd to 5th argument? */);"
        );
    }

    #[test]
    fn the_note_stays_where_the_comment_before_it_goes() {
        let text = "    (*v1)(a /* rdx=2, r8=v2, 4th to 6th argument? */);";
        let all = [(" /* rdx=", ", "), (", r8=", ", "), ("? */", "")];
        assert_eq!(
            shown(text, &all, &[]),
            "    (*v1)(a, 2, v2 /* 4th to 6th argument? */);"
        );
        assert_eq!(shown(text, &all, &[1]), "    (*v1)(a, 2, v2);");
        assert_eq!(
            shown(text, &[(" /* rdx=2, r8=v2? */", ", 2")], &[]),
            "    (*v1)(a, 2 /* 3rd to 6th argument? */);"
        );
        assert_eq!(
            shown(text, &[(" /* rdx=2, r8=v2? */", ", 2 /* r8=v2? */")], &[]),
            "    (*v1)(a, 2 /* r8=v2, 4th to 6th argument? */);"
        );
        assert_eq!(
            shown(text, &[(" /* rdx=2, r8=v2? */", ", 2, v2, v3")], &[]),
            "    (*v1)(a, 2, v2, v3);"
        );
    }

    #[test]
    fn a_prototype_with_all_its_parameters_in_registers_needs_no_note() {
        let text =
            "    f((*v1)(a /* 2nd to 5th argument? */), (*v2)(b /* 2nd to 5th argument? */));";
        assert_eq!(
            shown(text, &[], &[nth(text, text.find("(a").unwrap())]),
            "    f((*v1)(a), (*v2)(b /* 2nd to 5th argument? */));"
        );
    }

    #[test]
    fn what_stands_behind_the_note_is_no_place() {
        let text = "    (*v1)(a, b /* 3rd to 5th argument? */, rax=v2);";
        assert_eq!(
            shown(text, &[("b", "c")], &[]),
            text.replace("b /*", "c /*")
        );
    }
}
