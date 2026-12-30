//! The arguments the format string of a variadic call proves.
//!
//! The callee keeps every register for `va_arg`, so its code does not say how
//! many arguments it takes, and those it may not take are marked `/*?*/`. The
//! conversions of a format literal say it. This is decided on the text as it is
//! shown: `...` converts nothing, so an `int` for a `%I64d` passes 32 bits of the
//! 64 the callee reads, whatever the stored line converted it to. A `?` behind
//! the last conversion goes with them.

use super::{
    references::{Shown, shown},
    signed::{called_names, header_parts},
    strings::{Taken, arms, bare, cast_literal, literal_length, placeholder, taken},
    *,
};
use crate::types::signs::{self, Int, Type};

const MARK: &str = "/*?*/ ";
/// What says at the end of a list that the callee may take more.
const SURPLUS: &str = ", ?)";
/// Longer functions keep their marks.
const MAX_LINES: usize = 20_000;

/// What may go: a mark, by its line, where it starts, and where its argument
/// ends; or, with `surplus`, all of that, a `?` behind the last conversion.
struct Marked {
    line: usize,
    start: usize,
    end: usize,
    surplus: bool,
    /// The callee takes 64 bits.
    wide: bool,
}

/// [`signed::Said`], where a call of one of several functions of one name has
/// no type.
struct Certain<'s>(&'s dyn signs::Places);

impl signs::Places for Certain<'_> {
    fn place(&self, text: &str) -> Option<Type> {
        self.0.place(text)
    }

    fn argument(&self, _: &str, _: usize, _: usize, _: usize, _: usize) -> Option<Type> {
        None
    }
}

/// Whether all of `text` is a string literal.
fn is_literal(text: &str) -> bool {
    let text = cast_literal(text).unwrap_or(text);
    let text = text.strip_prefix('L').unwrap_or(text);
    text.starts_with('"') && literal_length(text) == Some(text.len())
}

impl Context<'_> {
    /// Takes the mark off the arguments of the whole function that a format
    /// string has a conversion for, and gives what each line changed reads as.
    pub(super) fn settle_formats(
        &self,
        lines: &[SourceLine],
        edits: &mut [Vec<LineEdit>],
    ) -> HashMap<String, String> {
        let mut out = HashMap::new();
        // Microsoft x64 passes each argument by its position in the list.
        if self.abi.name != "win64" || lines.len() > MAX_LINES {
            return out;
        }
        let Some(header) = lines.iter().position(|line| own_header(line, self.entry)) else {
            return out;
        };
        let texts: Vec<Shown> = (lines.iter().zip(&*edits))
            .map(|(line, edits)| shown(line, edits))
            .collect();
        if !(texts[header + 1..].iter())
            .any(|shown| shown.text.contains(MARK) || shown.text.contains(SURPLUS))
        {
            return out;
        }
        let called = called_names(lines, edits, &texts, header + 1);
        let mut marked = Vec::new();
        for &(line, (_, open), callee) in &called {
            if !self.folded(callee)
                && let Some(signature) = self.callee_signature(callee)
            {
                self.format_arguments(&texts[line].text, (line, open), &signature, &mut marked);
            }
        }
        if marked.is_empty() {
            return out;
        }
        // The last one first, so that the others stay where they are.
        marked.sort_by_key(|mark| std::cmp::Reverse((mark.line, mark.start)));
        let mut said = self.globals_said();
        for &(line, (from, open), callee) in &called {
            said.callees
                .entry(texts[line].text[from..open].to_owned())
                .and_modify(|known| *known = known.filter(|known| *known == callee))
                .or_insert(Some(callee));
        }
        let text = signs::Text {
            lines: (texts.iter())
                .map(|shown| shown.text.as_str())
                .enumerate()
                // What is before the body declares nothing.
                .map(|(line, text)| if line > header { text } else { "" })
                .collect(),
            returns: Type::Other,
            returns_declared: false,
            parameters: header_parts(&texts[header].text)
                .map(|(_, parameters)| parameters)
                .unwrap_or_default()
                .into_iter()
                .map(|parameter| (parameter.name, parameter.ty))
                .collect(),
            stated: HashMap::new(),
            wrapping: HashSet::new(),
            used: HashSet::new(),
        };
        // Each value an argument may be, with its mark.
        let mut values = Vec::new();
        for (index, mark) in marked.iter().enumerate() {
            if mark.surplus {
                continue;
            }
            let mut found = Vec::new();
            arms(
                text.lines[mark.line],
                (mark.start + MARK.len(), mark.end),
                0,
                &mut found,
            );
            values.extend((found.into_iter()).map(|(from, to)| (index, (mark.line, from, to))));
        }
        let spans: Vec<_> = values.iter().map(|&(_, span)| span).collect();
        let types = signs::types(&text, &Certain(&said), &spans);
        let mut kept = HashSet::new();
        for ((index, (line, from, to)), ty) in values.into_iter().zip(types) {
            let value = &text.lines[line][from..to];
            let number = value.starts_with(|c: char| c.is_ascii_digit());
            let proven = match ty {
                _ if is_literal(value) => true,
                // It passes the number, not the bits of one.
                Type::Float => false,
                _ if number && value.contains('.') => false,
                // `5` for `5LL` is an `int`; that `0x100000000` is none is
                // not looked at.
                _ if !marked[index].wide => true,
                _ if number => false,
                Type::Pointer(_) | Type::Int(Int { bits: 64, .. }) => true,
                _ => false,
            };
            if !proven {
                kept.insert(index);
            }
        }
        let mut new: BTreeMap<usize, String> = BTreeMap::new();
        for (index, mark) in marked.iter().enumerate() {
            if kept.contains(&index) {
                continue;
            }
            let end = match mark.surplus {
                true => mark.end,
                false => mark.start + MARK.len(),
            };
            new.entry(mark.line)
                .or_insert_with(|| text.lines[mark.line].to_owned())
                .replace_range(mark.start..end, "");
        }
        for (line, new) in new {
            out.insert(text.lines[line].to_owned(), new);
        }
        self.write_signs(&out, lines, edits);
        out
    }

    /// The marks in the list at `open` of `text`, the shown line `line`, that
    /// stand for a conversion of the format before them. `signature`, the
    /// callee's prototype, ends in a `char *` and `...`. Those past the last
    /// conversion are not among them: a function of that prototype may join
    /// strings, and takes them all. A `?` there shows no value: it goes where
    /// every conversion has its argument.
    fn format_arguments(
        &self,
        text: &str,
        (line, open): (usize, usize),
        signature: &Signature,
        out: &mut Vec<Marked>,
    ) {
        let Some(last) = signature.params.len().checked_sub(1).filter(|&last| {
            signature.variadic
                && self.points_to_char(&signature.params[last].1)
                && self.hidden_return(signature) == Ok(None)
        }) else {
            return;
        };
        let Some(spans) = call_arguments(text, open) else {
            return;
        };
        let Some(&span) = spans.get(last) else {
            return;
        };
        let (from, to) = bare(text, span);
        let format = match placeholder(&text[from..to]) {
            Some(address) => self.text_there(address),
            None => {
                let given = &text[from..to];
                let given = cast_literal(given).unwrap_or(given);
                is_literal(given).then(|| given.to_owned())
            }
        };
        let Some(taken) = format.as_deref().and_then(taken) else {
            return;
        };
        // Of a list that is shorter, which argument is missing is not known.
        if taken.contains(&Taken::Doubtful) || spans.len() < last + 1 + taken.len() {
            return;
        }
        let count = taken.len();
        for (&(from, end), taken) in spans.iter().skip(last + 1).zip(taken) {
            let start = end - text[from..end].trim_start().len();
            let Some(value) = text[start..end].strip_prefix(MARK) else {
                continue;
            };
            let wide = matches!(taken, Taken::Wide | Taken::Text);
            // Which register holds a number is another doubt.
            let doubted = value.starts_with("/*") && (wide || !value.starts_with("/*low "));
            if taken != Taken::Float && !doubted && !value.contains(" /* or ") {
                out.push(Marked {
                    line,
                    start,
                    end,
                    surplus: false,
                    wide,
                });
            }
        }
        // A format without a conversion may as well be the first of the
        // strings a function joins. One the text shows by its address alone
        // does not let a reader count.
        let all = last + 1 + count;
        if count != 0
            && placeholder(&text[from..to]).is_none()
            && spans.len() == all + 1
            && text[spans[all - 1].1..].starts_with(SURPLUS)
            && (spans[last + 1..all].iter()).all(|&(from, to)| text[from..to].trim() != "?")
        {
            out.push(Marked {
                line,
                start: spans[all - 1].1,
                end: spans[all].1,
                surplus: true,
                wide: false,
            });
        }
    }
}
