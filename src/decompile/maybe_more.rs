//! The note `2nd to 5th argument?` behind the list of a call through a
//! pointer (`RecoveredCall::maybe_more`), for what reads a finished text.
//!
//! The note says that a stored value may be an argument, and nothing about the
//! list, the names in the text or how long a line is. Many passes read a
//! comment behind a list as what it lists, so those over a finished text work
//! without it: the loaded types get the text with the note cut out and put it
//! back ([`cut`], `types::present::noted`), and the readable view keeps the
//! note only where its text is otherwise what it is without one
//! ([`same_text`]).

use std::ops::Range;

/// The note of one call in a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Note {
    /// What the note adds to the line: ` /* 2nd to 5th argument? */`, or
    /// `, 2nd to 5th argument` behind the registers of another note.
    pub(crate) at: Range<usize>,
    /// The first place it names, from 1 on.
    pub(crate) first: usize,
    /// The last one.
    pub(crate) last: usize,
}

/// How the note names the places from `first` to `last`; none where `first`
/// is no register position of Microsoft x64.
pub(crate) fn wording(first: usize, last: usize) -> Option<String> {
    let first = ["1st", "2nd", "3rd", "4th"].get(first.checked_sub(1)?)?;
    Some(format!("{first} to {last}th argument"))
}

/// The notes of `line`, in order.
pub(crate) fn notes(line: &str) -> Vec<Note> {
    const END: &str = "th argument? */";
    let mut found = Vec::new();
    if !line.contains(END) {
        return found;
    }
    let code = super::guesses::code_ranges(line);
    for (at, _) in line.match_indices(END) {
        let Some(comment) = line[..at].rfind("/* ") else {
            continue;
        };
        // A comment and no literal: what is before it is code.
        if !(code.iter()).any(|range| range.end == comment) {
            continue;
        }
        let entry = line[comment..at]
            .rfind(", ")
            .map_or(comment + 3, |comma| comment + comma + 2);
        let Some((first, last)) = line[entry..at].split_once(" to ") else {
            continue;
        };
        let first = ["1st", "2nd", "3rd", "4th"]
            .iter()
            .position(|name| *name == first);
        let (Some(first), Ok(last)) = (first, last.parse()) else {
            continue;
        };
        let end = at + END.len();
        let at = if entry > comment + 3 {
            entry - 2..end - "? */".len()
        } else {
            line[..comment].trim_end().len()..end
        };
        found.push(Note {
            at,
            first: first + 1,
            last,
        });
    }
    found
}

/// `line` without its notes; none where it has none.
pub(crate) fn cut(line: &str) -> Option<String> {
    let notes = notes(line);
    let mut last = 0;
    let mut out = String::new();
    for note in &notes {
        out.push_str(&line[last..note.at.start]);
        last = note.at.end;
    }
    (!notes.is_empty()).then(|| out + &line[last..])
}

/// `lines` without the notes; none where no line has one.
pub(crate) fn without(lines: &[String]) -> Option<Vec<String>> {
    lines.iter().any(|line| !notes(line).is_empty()).then(|| {
        (lines.iter())
            .map(|line| cut(line).unwrap_or_else(|| line.clone()))
            .collect()
    })
}

/// Whether `noted` is `plain` but for the notes.
pub(crate) fn same_text(noted: &[String], plain: &[String]) -> bool {
    noted.len() == plain.len()
        && (noted.iter().zip(plain)).all(|(noted, plain)| match cut(noted) {
            Some(noted) => noted == *plain,
            None => noted == plain,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_cut_with_the_space_or_the_comma_before_it() {
        for (line, plain) in [
            ("    (*v1)(a /* 2nd to 5th argument? */);", "    (*v1)(a);"),
            ("    (*v1)(/* 1st to 6th argument? */);", "    (*v1)();"),
            (
                "    (*v1)(a /* rdx=v1, 3rd to 5th argument? */, 1);",
                "    (*v1)(a /* rdx=v1? */, 1);",
            ),
            (
                "    f((*v1)(? /* 1st to 5th argument? */), (*v2)(b /* 2nd to 7th argument? */));",
                "    f((*v1)(?), (*v2)(b));",
            ),
        ] {
            assert_eq!(cut(line).as_deref(), Some(plain));
        }
    }

    #[test]
    fn a_literal_or_another_note_is_none() {
        for line in [
            "    f(a, \"/* 2nd to 5th argument? */\");",
            "    f(a /* rdx=v1? */);",
            "    f(a /* the 5th argument? */);",
        ] {
            assert_eq!(cut(line), None, "{line}");
        }
    }

    #[test]
    fn a_note_says_which_places_it_names() {
        let found = notes("    (*v1)(a /* 2nd to 7th argument? */);");
        assert_eq!((found[0].first, found[0].last), (2, 7));
        assert_eq!(wording(2, 7).as_deref(), Some("2nd to 7th argument"));
        assert_eq!(wording(5, 7), None);
    }

    /// `v1` is named by the other note alone, which then goes with it, and a
    /// line with the note is too long to take in a load: both as without it.
    #[test]
    fn the_readable_text_is_what_it_is_without_a_note() {
        let long = "v2 + 0x1000 + v2 * 0x11 + v2 * 0x21 + v2 * 0x31 + v2 * 0x41 + v2 * 0x51";
        for call in [
            "    (**(uint64_t*)(*rcx))(rcx /* rdx=v1, 3rd to 5th argument? */);".to_owned(),
            "    (**(uint64_t*)(*rcx))(rcx /* 2nd to 5th argument? */);".to_owned(),
            format!("    (**(uint64_t*)(*rcx))({long}, {long} /* 3rd to 5th argument? */);"),
        ] {
            let text = [
                "uint64_t f(uint64_t *rcx) {",
                "    uint64_t v1 = *(uint64_t*)(rcx + 0x18);",
                "    uint64_t v2 = *(uint64_t*)(rcx + 0x20);",
                &call,
                "    return 0;",
                "}",
            ];
            let mut noted: Vec<String> = text.map(str::to_owned).to_vec();
            let mut plain = without(&noted).unwrap();
            super::super::guesses::apply(&mut noted, true, &Default::default());
            super::super::guesses::apply(&mut plain, true, &Default::default());
            assert!(same_text(&noted, &plain), "{noted:#?} {plain:#?}");
        }
    }
}
