//! Stack arguments a call shows the low bits of, where the callee's own
//! prototype declares them no wider: the bits above are no part of them, and
//! what the stored text says of a wider read is settled
//! ([`Applied::settled`]).

use super::*;

/// The calls judged, by where their argument lists start: the line's text
/// (`Judged::line`) and the offset in it.
#[derive(Debug, Default)]
pub(super) struct Judged(BTreeMap<(usize, usize), (u64, bool)>);

impl Judged {
    fn line(text: &str) -> usize {
        text.as_ptr() as usize
    }

    /// Any copy of a call left as printed settles nothing.
    pub(super) fn note(&mut self, text: &str, after: usize, callee: u64, declared: bool) {
        let judged = self
            .0
            .entry((Self::line(text), after))
            .or_insert((callee, true));
        judged.1 &= declared && judged.0 == callee;
    }

    /// The functions each printed call of which in `lines` is settled, and
    /// the number of those calls. A call by a name another function's call
    /// is printed by, or that was not judged, leaves its callee out.
    pub(super) fn settled(&self, lines: &[SourceLine]) -> BTreeMap<u64, usize> {
        let mut settled = BTreeMap::new();
        let callees: BTreeSet<u64> = self
            .0
            .values()
            .filter_map(|&(callee, declared)| declared.then_some(callee))
            .collect();
        for callee in callees {
            let mut names = BTreeSet::new();
            let mut count = 0;
            let whole = self.0.iter().filter(|(_, judged)| judged.0 == callee).all(
                |(&(line, after), &(_, declared))| {
                    let text = lines.iter().find(|shown| Self::line(&shown.text) == line);
                    let name = text.and_then(|shown| called_name(&shown.text[..after]));
                    count += 1;
                    names.extend(name);
                    declared && name.is_some()
                },
            );
            let printed: usize = lines
                .iter()
                .filter(|line| !line.text.trim_start().starts_with("//"))
                .flat_map(|line| {
                    line.text
                        .match_indices('(')
                        .filter_map(|(open, _)| called_name(&line.text[..open]))
                })
                .filter(|name| names.contains(name))
                .count();
            if whole && printed == count {
                settled.insert(callee, count);
            }
        }
        settled
    }
}

/// The last word of a callee's name that ends `text`.
fn called_name(text: &str) -> Option<&str> {
    let start = text
        .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_')
        .len();
    (start < text.len()).then(|| &text[start..])
}

impl Context<'_> {
    /// Whether the call whose list starts at `after` shows one argument for
    /// each parameter of `signature`, one of them at least only with the
    /// bits its caller wrote (`/*low 32*/`), and none with fewer than its
    /// parameter has.
    pub(super) fn widths_declared(&self, text: &str, after: usize, signature: &Signature) -> bool {
        if signature.variadic || self.hidden_return(signature) != Ok(None) {
            return false;
        }
        let (Some((listed, _)), Some(spans)) =
            (listed_arguments(text, after), call_arguments(text, after))
        else {
            return false;
        };
        let mut noted = false;
        listed == signature.params.len()
            && spans.len() >= listed
            && signature
                .params
                .iter()
                .zip(spans)
                .all(|((_, ty), (from, to))| {
                    let argument = text[from..to].trim();
                    let argument = argument.strip_prefix("/*?*/ ").unwrap_or(argument);
                    let Some(rest) = argument.strip_prefix("/*low ") else {
                        return true;
                    };
                    noted = true;
                    rest.split_once("*/ ")
                        .and_then(|(bits, _)| bits.parse::<u64>().ok())
                        .zip(self.size_of(&self.strip(ty)))
                        .is_some_and(|(bits, size)| size != 0 && size * 8 <= bits)
                })
            && noted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> SourceLine {
        SourceLine {
            text: text.into(),
            source: None,
            call_sites: Vec::new(),
            stack_accesses: Vec::new(),
            tokens: Vec::new(),
            frame_store: None,
        }
    }

    /// Each call of a function the text prints has to be judged, and
    /// settled.
    #[test]
    fn one_call_not_settled_leaves_its_callee_out() {
        let lines = [
            line("// may read more: sub_10()"),
            line("    sub_10(1); sub_20(2);"),
            line("    v1 = my_sub_10(1) + sub_20(3);"),
        ];
        let after = |line: usize, call: &str| lines[line].text.find(call).unwrap() + call.len() - 1;
        let mut judged = Judged::default();
        judged.note(&lines[1].text, after(1, "sub_10("), 0x10, true);
        judged.note(&lines[1].text, after(1, "sub_20("), 0x20, true);
        // The second call of `sub_20` was not judged.
        assert_eq!(judged.settled(&lines), BTreeMap::from([(0x10, 1)]));
        judged.note(&lines[2].text, after(2, " sub_20("), 0x20, true);
        assert_eq!(
            judged.settled(&lines),
            BTreeMap::from([(0x10, 1), (0x20, 2)])
        );
        // Shown twice, once as printed.
        judged.note(&lines[1].text, after(1, "sub_10("), 0x10, false);
        assert_eq!(judged.settled(&lines), BTreeMap::from([(0x20, 2)]));
    }
}
