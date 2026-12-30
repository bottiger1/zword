//! Addresses in an array by the element they are of.
//!
//! `memcpy((uint64_t)v5 + (uint64_t)v2 * 4, ..)` counts bytes from a pointer
//! to items of 4 bytes: `memcpy(&v5[v2], ..)`. Only what a function of the C
//! library takes as `void *` is written so, which a pointer to any object
//! converts to.

use super::references::shown;
use super::{Context, INTEGER_CAST, LineEdit, SourceLine, Ty, call_arguments, in_name, name_end};
use crate::types::linear::Names;
use crate::types::model::Encoding;
use crate::types::operand;

/// Such functions, and how many of their first arguments are addresses.
const COPIES: [(&str, usize); 4] = [("memcpy", 2), ("memmove", 2), ("memcmp", 2), ("memset", 1)];

impl Context<'_> {
    /// Writes the sums `line` gives such a function as elements.
    pub(super) fn name_elements(&self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        if line.text.starts_with("//") || !line.text.contains("(uint64_t)") {
            return;
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
        let shown = shown(line, edits);
        let Some(code) = operand::code(&shown.text) else {
            return;
        };
        let mut changes = Vec::new();
        for (name, count) in COPIES {
            for (at, _) in code.match_indices(name) {
                let after = at + name.len();
                if !code[after..].starts_with('(')
                    || at > 0 && in_name(code.as_bytes(), at - 1)
                    || code[..at].ends_with([':', '.', '>', '~'])
                {
                    continue;
                }
                let arguments = call_arguments(&code, after).unwrap_or_default();
                for (index, &(from, to)) in arguments.iter().enumerate().take(count) {
                    let written = index == 0 && name != "memcmp";
                    // A note in it says something of the sum.
                    if shown.text.get(from..to) != Some(&code[from..to]) {
                        continue;
                    }
                    if let Some(element) = self.element_at(&code[from..to], written) {
                        changes.push((from, to, element));
                    }
                }
            }
        }
        // The last first, so those before keep their places.
        changes.sort();
        let mut next = usize::MAX;
        for (from, to, element) in changes.into_iter().rev() {
            // A copy in an argument of another: the text of it has moved.
            if to > next {
                continue;
            }
            next = from;
            let from = from + code[from..to].len() - code[from..to].trim_start().len();
            shown.respell(line, edits, (from, to), &element);
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
    }

    /// `&p[i]` for `sum`, the number of a pointer `p` and `i` times the size
    /// of what it points to; `written` where the callee writes there.
    fn element_at(&self, sum: &str, written: bool) -> Option<String> {
        let (base, index, wide, size) = scaled(sum)?;
        let Ty::Pointer {
            to,
            reference: false,
            ..
        } = self.strip(&self.place(base)?)
        else {
            return None;
        };
        let (constant, volatile) = self.qualifiers(&to)?;
        (!volatile
            && !(constant && written)
            && !matches!(self.strip(&to), Ty::Void | Ty::Function(_))
            && self.size_of(&to) == Some(size)
            // Multiplied in fewer bits it may be another element.
            && (wide || self.is_wide(index))
            && self.is_integer(index))
        .then(|| format!("&{base}[{index}]"))
    }

    /// Whether `name` is an integer of 64 bits.
    fn is_wide(&self, name: &str) -> bool {
        name_end(name.as_bytes(), 0) == name.len()
            && match self.place(name) {
                Some(ty) => self.size_of(&ty) == Some(8),
                None => Names::integer(self, name) == Some(8),
            }
    }

    /// Whether C computes `text` of nothing but integers.
    fn is_integer(&self, text: &str) -> bool {
        let bytes = text.as_bytes();
        let mut at = 0;
        while at < text.len() {
            let start = at;
            at = name_end(bytes, at);
            if at == start {
                let spaced = text[..at].ends_with(' ') && text[at + 1..].starts_with(' ');
                match bytes[at] {
                    b' ' | b'(' | b')' => {}
                    b'+' | b'-' | b'*' if spaced => {}
                    _ => return false,
                }
                at += 1;
                continue;
            }
            while let Some(step) = ["->", "."]
                .iter()
                .find(|step| text[at..].starts_with(**step))
            {
                at = name_end(bytes, at + step.len());
            }
            let name = &text[start..at];
            let cast = matches!(name, "uint32_t" | "int32_t" | "uint64_t" | "int64_t")
                && text[..start].ends_with('(')
                && text[at..].starts_with(')');
            let known = cast
                || operand::number(name.trim_end_matches('u')).is_some()
                || match self.place(name) {
                    Some(ty) => matches!(
                        self.strip(&ty),
                        Ty::Base {
                            encoding: Encoding::Signed | Encoding::Unsigned,
                            ..
                        }
                    ),
                    None => Names::integer(self, name).is_some(),
                };
            if !known || text[at..].starts_with(['(', '[']) {
                return false;
            }
        }
        true
    }
}

/// The parts of `(uint64_t)p + (uint64_t)i * 4`, in either order and with a
/// shift for the product: `p`, `i`, whether `i` is converted to 64 bits, and
/// the 4.
fn scaled(sum: &str) -> Option<(&str, &str, bool, u64)> {
    let mut plus = operand::operators(sum, 0, sum.len())
        .into_iter()
        .filter(|operator| operator.precedence() != operand::MULTIPLY);
    let at = plus.next().filter(|plus| plus.text == "+")?.at;
    if plus.next().is_some() {
        return None;
    }
    let sides = [sum[..at].trim(), sum[at + 1..].trim()];
    let (base, product) = match sides.map(|side| place_of(side)) {
        [Some(base), _] => (base, sides[1]),
        [_, Some(base)] => (base, sides[0]),
        _ => return None,
    };
    let product = inside(product).unwrap_or(product);
    let by = operand::operators(product, 0, product.len());
    let [by] = by.as_slice() else {
        return None;
    };
    let factor = operand::number(product[by.end()..].trim().trim_end_matches('u'))?;
    let size = match by.text {
        "*" => factor,
        "<<" if factor < 16 => 1 << factor,
        _ => return None,
    };
    let index = product[..by.at].trim();
    let (index, wide) = match index.strip_prefix(INTEGER_CAST) {
        Some(index) => (inside(index).unwrap_or(index), true),
        None => (index, false),
    };
    Some((base, index, wide, size))
}

/// The variable or member converted in `(uint64_t)p`.
fn place_of(text: &str) -> Option<&str> {
    let place = text.strip_prefix(INTEGER_CAST)?;
    let path = place.replace("->", ".");
    (!path.is_empty()
        && (0..path.len()).all(|at| in_name(path.as_bytes(), at) || path.as_bytes()[at] == b'.'))
    .then_some(place)
}

/// What the parentheses around the whole of `text` hold.
fn inside(text: &str) -> Option<&str> {
    let (_, close) = operand::enclosing(text, 1, 1).ok()??;
    (text.starts_with('(') && close + 1 == text.len()).then(|| &text[1..close])
}

#[cfg(test)]
mod tests {
    use super::scaled;

    #[test]
    fn a_product_of_a_size_and_a_pointer_are_told_apart() {
        for (sum, parts) in [
            ("(uint64_t)p + (uint64_t)i * 4", Some(("p", "i", true, 4))),
            (
                "(uint64_t)p + (uint64_t)(i + 1) * 0x18",
                Some(("p", "i + 1", true, 24)),
            ),
            (
                "((uint64_t)(uint32_t)i << 4) + (uint64_t)a->p",
                Some(("a->p", "(uint32_t)i", true, 16)),
            ),
            ("(uint64_t)i * 8u + (uint64_t)p", Some(("p", "i", true, 8))),
            // Multiplied in the bits `i` has.
            ("(uint64_t)p + i * 4", Some(("p", "i", false, 4))),
            // Multiplied before it is converted, or not at all.
            ("(uint64_t)p + (uint64_t)(i * 4)", None),
            ("(uint64_t)p + i", None),
            // More than one element, or bytes from it.
            ("(uint64_t)p + (uint64_t)i * 4 + 8", None),
            ("(uint64_t)p - (uint64_t)i * 4", None),
            ("(uint64_t)f(p) + (uint64_t)i * 4", None),
            ("(uint64_t)*p + (uint64_t)i * 4", None),
            ("p + (uint64_t)i * 4", None),
            ("(uint64_t)p + (uint64_t)(a) + b * 4", None),
            ("", None),
            ("(uint64_t) + (uint64_t)i * 4", None),
        ] {
            assert_eq!(scaled(sum), parts, "{sum}");
        }
    }
}
