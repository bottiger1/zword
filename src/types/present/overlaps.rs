//! Edits of one line that claim the same bytes.
//!
//! Each pass keeps clear of the edits before it. Where one does not, only
//! one of the two can be made: the texts of both, one after the other, are
//! a mix no pass meant. An edit that covers the other stays, for its text
//! was made for the whole range and what it covers is no longer shown. Of
//! two that cover each other in part, the first of the line stays. What is
//! lost may be a conversion the value needs, so a text that lost one is
//! not proven ([`LOST`]).

use super::LineEdit;

/// The reason a text that lost an edit gives.
pub(super) const LOST: &str = "two changes of one place of the text overlap: only one is shown";

/// Those of `edits` that can be made in `text` together, in its order, each
/// with its place in `edits`.
pub(super) fn apart<'a>(text: &str, edits: &'a [LineEdit]) -> Vec<(usize, &'a LineEdit)> {
    let mut sorted: Vec<(usize, &LineEdit)> = (edits.iter().enumerate())
        .filter(|(_, edit)| text.get(edit.start..edit.end).is_some())
        .collect();
    sorted.sort_by_key(|(_, edit)| (edit.start, edit.end));
    let mut kept: Vec<(usize, &LineEdit)> = Vec::with_capacity(sorted.len());
    for (index, edit) in sorted {
        // One that begins where the edit does and ends in it.
        while kept.last().is_some_and(|(_, last)| {
            last.start < last.end && last.start == edit.start && last.end < edit.end
        }) {
            kept.pop();
        }
        if kept.last().is_none_or(|(_, last)| last.end <= edit.start) {
            kept.push((index, edit));
        }
    }
    kept
}

/// Leaves of `edits` what [`apart`] keeps; false where that lost one that
/// another does not repeat. Edits that are apart stay as they are.
pub(super) fn settle(text: &str, edits: &mut Vec<LineEdit>) -> bool {
    let kept = apart(text, edits);
    if kept.len() == edits.len() {
        return true;
    }
    let kept: Vec<LineEdit> = kept.into_iter().map(|(_, edit)| edit.clone()).collect();
    let before = std::mem::replace(edits, kept);
    before.iter().all(|edit| {
        (edits.iter())
            .any(|kept| (kept.start, kept.end, &kept.text) == (edit.start, edit.end, &edit.text))
    })
}

#[cfg(test)]
mod tests {
    use super::super::{LineEdit, references};
    use super::{apart, settle};
    use crate::decompile::SourceLine;

    const TEXT: &str = "    f(v3, 0 - v2 /* r8=v3 */);";

    fn edit(text: &str, old: &str, new: &str) -> LineEdit {
        let start = text.find(old).unwrap();
        LineEdit {
            start,
            end: start + old.len(),
            text: new.to_owned(),
            kind: "argument",
            was: old.to_owned(),
        }
    }

    /// `text` with `edits` made.
    fn made(text: &str, edits: &[LineEdit]) -> String {
        let line = SourceLine {
            text: text.to_owned(),
            source: None,
            call_sites: Vec::new(),
            stack_accesses: Vec::new(),
            tokens: Vec::new(),
            frame_store: None,
        };
        references::shown(&line, edits).text
    }

    #[test]
    fn an_edit_inside_another_goes_with_it() {
        let argument = edit(TEXT, ", 0 - v2 /* r8=v3 */", "");
        let inside = edit(TEXT, "v2", "(uint64_t)v2");
        for mut edits in [
            vec![argument.clone(), inside.clone()],
            vec![inside.clone(), argument.clone()],
        ] {
            assert_eq!(made(TEXT, &edits), "    f(v3);");
            assert!(!settle(TEXT, &mut edits));
            assert_eq!(edits, std::slice::from_ref(&argument));
        }
        // Also one that begins where the other does.
        let first = edit(TEXT, ", 0", ", 1");
        let edits = [first, argument];
        assert_eq!(made(TEXT, &edits), "    f(v3);");
    }

    #[test]
    fn of_two_that_overlap_in_part_the_first_stays() {
        let one = edit(TEXT, "v3, 0", "a, b");
        let other = edit(TEXT, "0 - v2", "c");
        for edits in [[one.clone(), other.clone()], [other, one]] {
            assert_eq!(made(TEXT, &edits), "    f(a, b - v2 /* r8=v3 */);");
        }
    }

    #[test]
    fn edits_that_touch_or_repeat_lose_nothing() {
        let value = edit(TEXT, "v2", "p");
        let mut cast = value.clone();
        (cast.end, cast.text) = (cast.start, "(uint64_t)".to_owned());
        let mut note = value.clone();
        (note.start, note.text) = (note.end, "[0]".to_owned());
        // In any order, and left in it.
        let mut edits = vec![value.clone(), note, cast];
        let before = edits.clone();
        assert_eq!(
            made(TEXT, &edits),
            "    f(v3, 0 - (uint64_t)p[0] /* r8=v3 */);"
        );
        assert!(settle(TEXT, &mut edits));
        assert_eq!(edits, before);
        let mut twice = vec![value.clone(), value.clone()];
        assert!(settle(TEXT, &mut twice));
        assert_eq!(twice, [value]);
    }

    #[test]
    fn an_edit_that_no_place_of_the_line_has_is_left_out() {
        let text = "    f(\"\u{e9}\", v2);";
        let letter = text.find('\u{e9}').unwrap();
        let mut inside = edit(text, "v2", "x");
        (inside.start, inside.end) = (letter + 1, letter + 2);
        let mut beyond = inside.clone();
        (beyond.start, beyond.end) = (text.len(), text.len() + 1);
        let mut turned = inside.clone();
        (turned.start, turned.end) = (letter, letter - 1);
        let mut edits = vec![turned, beyond, edit(text, "v2", "p"), inside];
        assert_eq!(made(text, &edits), "    f(\"\u{e9}\", p);");
        assert_eq!(apart(text, &edits).len(), 1);
        assert!(!settle(text, &mut edits));
    }
}
