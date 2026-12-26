//! Names for values the code keeps in a frame slot debug information names,
//! where the text has the value alone (`decompile::parked_values`):
//! `int s = f(a);` for `uint32_t v1 = f(a);`, which the code stores in the
//! slot of `s` and loads from there at each use.
//!
//! The decompiler marks the line that gives such a value its variable with
//! the slot ([`FrameStore::Held`]). The variable takes the slot's name where
//! that is one name: every line that writes the variable is marked with the
//! one slot, the debug information has one variable there, and the text has
//! no other access to it. Otherwise the text stays as it is: no name is
//! better than a wrong one.

use std::collections::BTreeMap;

use super::*;
use crate::decompile::private_stores::FrameStore;

/// A variable of the text and the source variable it is.
#[derive(Debug, Clone)]
pub(super) struct Parked {
    /// The text's variable (`v1`).
    pub value: String,
    pub name: String,
    pub ty: Ty,
}

/// Where the text `name` stands as a word in `text`: not a part of another
/// word.
fn words<'t>(text: &'t str, name: &'t str) -> impl Iterator<Item = usize> + 't {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name)
        .map(|(at, _)| at)
        .filter(move |&at| {
            !text[..at].ends_with(word) && !text[at + name.len()..].starts_with(word)
        })
}

/// Whether every word `name` of the lines, with their edits made, is the
/// text's variable of that name.
///
/// The stored text says so by its tokens. An edit is text alone, and may
/// bring in what the types name so: a function, a tag, a global, a member,
/// an enumerator. So it must have the word as often as the text it stands
/// for, and nowhere such a name stands. A word in a comment or a string
/// speaks of the variable or of something else: that is not known.
fn is_variable_alone(name: &str, lines: &[SourceLine], edits: &[Vec<LineEdit>]) -> bool {
    lines.iter().zip(edits).all(|(line, edits)| {
        let locals: HashSet<usize> = line
            .tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Local)
            .filter_map(|token| {
                let at = token.start as usize;
                let shown = line.text.get(at..at + usize::from(token.len))?;
                let bare = shown.trim_start_matches('&');
                (bare == name).then(|| at + shown.len() - bare.len())
            })
            .collect();
        let stored: Vec<usize> = words(&line.text, name).collect();
        if !stored.iter().all(|at| locals.contains(at))
            || !edits.iter().all(|edit| {
                words(&edit.text, name).count()
                    == stored
                        .iter()
                        .filter(|at| (edit.start..edit.end).contains(at))
                        .count()
            })
        {
            return false;
        }
        let shown = edited_line(line, edits);
        let mut found = words(&shown, name).peekable();
        if found.peek().is_none() {
            return true;
        }
        let Some(code) = operand::code(&shown) else {
            return false;
        };
        found.all(|at| {
            let before = &code[..at];
            let after = code[at + name.len()..].trim_start();
            let spaced = before.trim_end();
            code[at..].starts_with(name)
                && !before.ends_with("->")
                && !(before.ends_with('.') && !before.ends_with(".."))
                && !after.starts_with('(')
                && !(after.starts_with(':') && spaced.is_empty())
                && !["struct", "union", "enum", "class", "goto"]
                    .iter()
                    .any(|tag| words(spaced, tag).any(|at| at + tag.len() == spaced.len()))
        })
    })
}

/// `text` with the word `from` replaced by `to`.
fn renamed(text: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for at in words(text, from) {
        out.push_str(&text[last..at]);
        out.push_str(to);
        last = at + from.len();
    }
    out.push_str(&text[last..]);
    out
}

impl Context<'_> {
    /// Finds the variables that take a slot's name. A slot whose only lines
    /// are the stores the readable view leaves out is shown without its
    /// name then: the value has it.
    pub(super) fn plan_parked(&mut self, function: &[SourceLine]) {
        self.parked.clear();
        let held = |line: &SourceLine| match &line.frame_store {
            Some(FrameStore::Held { slots }) => Some(slots.clone()),
            _ => None,
        };
        if self.slots.is_empty() || !function.iter().any(|line| held(line).is_some()) {
            return;
        }
        let Some((codes, uses)) = own::uses(function, &[]) else {
            return;
        };
        let spans: Vec<(i64, i64)> = self
            .slots
            .iter()
            .filter_map(|(&offset, var)| {
                let size = i64::try_from(self.size_of(&var.ty)?).ok()?;
                Some((offset, offset.saturating_add(size)))
            })
            .collect();
        // What the text itself has of the frame.
        let mut printed: HashSet<i64> = HashSet::new();
        for line in function {
            if line.text.starts_with("//") {
                continue;
            }
            let parked = matches!(line.frame_store, Some(FrameStore::Parked { .. }));
            let declares = line.text.ends_with(';') && !line.text.contains(['=', '(']);
            for token in &line.tokens {
                let at = token.start as usize;
                if !(parked || declares)
                    && token.kind == TokenKind::Local
                    && let Some(offset) = line
                        .text
                        .get(at..at + usize::from(token.len))
                        .and_then(|name| slot_offset(name.trim_start_matches('&')))
                {
                    printed.insert(offset);
                }
            }
            if line.text.contains(self.stack_pointer)
                && let Some(code) = operand::code(&line.text)
            {
                printed.extend(
                    calls::stack_addresses(&code, self.stack_pointer)
                        .into_iter()
                        .map(|(_, _, offset)| offset),
                );
            }
        }
        let mut found: Vec<(usize, i64, Parked)> = Vec::new();
        for (value, uses) in &uses {
            if !own::is_value(value)
                || uses.declared != 1
                || self.vars.contains_key(value)
                || self.display(value) != *value
                || uses.others.iter().any(|&(line, start, _)| {
                    let before = &codes[line][..start];
                    before.ends_with('&') && !before.ends_with("&&")
                })
            {
                continue;
            }
            let Some(&(first, _)) = uses.moves.first() else {
                continue;
            };
            // The named slots of each line that writes it: one, the same.
            let mut slots: Vec<(i64, i64)> = Vec::new();
            let marked = uses.moves.iter().all(|&(line, _)| {
                let Some(held) = held(&function[line]) else {
                    return false;
                };
                let before = slots.len();
                slots.extend(held.into_iter().filter(|(offset, _)| {
                    self.slots.get(offset).is_some_and(|var| var.name.is_some())
                }));
                slots.len() > before
            });
            slots.sort_unstable();
            slots.dedup();
            let &[(offset, size)] = slots.as_slice() else {
                continue;
            };
            let var = &self.slots[&offset];
            let ty = self.strip(&var.ty);
            let bytes = u64::try_from(size).ok();
            let spelled = self.spellings.get(value).map(String::as_str);
            let alike = match (&ty, spelled) {
                (
                    Ty::Base {
                        encoding: Encoding::Float,
                        ..
                    },
                    Some(spelled),
                ) => spelled == if size == 4 { "float" } else { "double" },
                (Ty::Base { .. } | Ty::Pointer { .. }, Some(_)) => {
                    self.integer_widths.get(value).copied() == bytes
                        || matches!(ty, Ty::Pointer { .. })
                            && spelled.is_some_and(|spelled| spelled.ends_with('*'))
                }
                (_, Some(_)) => {
                    self.enum_of_type(&ty).is_some()
                        && self.integer_widths.get(value).copied() == bytes
                }
                _ => false,
            };
            let end = offset.saturating_add(size);
            if !marked
                || !alike
                || self.size_of(&var.ty) != bytes
                || self.shared_slots.contains(&offset)
                || self.names_a_parameter(var)
                || spans
                    .iter()
                    .any(|&(from, to)| from != offset && from < end && offset < to)
                || printed.iter().any(|at| (offset..end).contains(at))
            {
                continue;
            }
            found.push((
                first,
                offset,
                Parked {
                    value: value.clone(),
                    name: var.name.clone().unwrap_or_default(),
                    ty: var.ty.clone(),
                },
            ));
        }
        found.sort_by_key(|(line, ..)| *line);
        for (_, offset, parked) in found {
            self.slots.remove(&offset);
            self.parked.push(parked);
        }
    }

    /// The types [`Self::plan_parked`] found, for the plan of the variables'
    /// declarations.
    pub(super) fn type_parked(&mut self) {
        for parked in &self.parked {
            if matches!(self.strip(&parked.ty), Ty::Pointer { .. }) {
                self.vars.insert(
                    parked.value.clone(),
                    Var {
                        name: None,
                        ty: parked.ty.clone(),
                        source: PROPAGATED.to_owned(),
                    },
                );
            }
        }
    }

    /// The type a parked integer is declared with in place of the stored
    /// text's `spelled`.
    pub(super) fn parked_integer(&self, value: &str, spelled: &str) -> Option<Ty> {
        let parked = self.parked.iter().find(|parked| parked.value == value)?;
        let ty = self.strip(&parked.ty);
        let whole = matches!(
            ty,
            Ty::Base {
                encoding: Encoding::Signed | Encoding::Unsigned,
                ..
            }
        ) || self.enum_of_type(&ty).is_some();
        let integer = spelled.starts_with("uint") || spelled == "int32_t";
        (whole && self.size_of(&ty) == cast_size(spelled) && integer).then_some(ty)
    }

    /// Shows the variables of [`Self::plan_parked`] by their names, once
    /// every other edit is made. A name something else in the text has gets
    /// a number (`s_2`), as another variable of that name does. A page of
    /// the text has the names `whole` the whole of it gave. `settled` are the
    /// edits before the text's own words were moved between its lines.
    pub(super) fn name_parked(
        &self,
        function: &[SourceLine],
        definitions: &[SourceLine],
        lines: &[SourceLine],
        whole: Option<&BTreeMap<String, String>>,
        settled: Option<&[Vec<LineEdit>]>,
        edits: &mut [Vec<LineEdit>],
    ) -> BTreeMap<String, String> {
        let mut given = BTreeMap::new();
        if self.parked.is_empty() {
            return given;
        }
        let mut taken: HashSet<String> = HashSet::new();
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let mut take = |text: &str| {
            // Without the comments, whose words name nothing.
            if text.starts_with("//") {
                return;
            }
            let code = operand::code(text);
            for name in code
                .as_deref()
                .unwrap_or(text)
                .split(|c| !word(c))
                .filter(|name| !name.is_empty())
            {
                if !taken.contains(name) {
                    taken.insert(name.to_owned());
                }
            }
        };
        for line in definitions.iter().chain(function) {
            take(&line.text);
            for token in &line.tokens {
                if let (
                    TokenKind::Function | TokenKind::Import,
                    Some(EntityRef::Address { address }),
                ) = (token.kind, token.entity)
                    && let Some(name) = self.function_name(address)
                {
                    take(&name);
                }
            }
        }
        for (line, edits) in lines.iter().zip(&*edits) {
            take(&edited_line(line, edits));
        }
        for var in self.vars.values().chain(self.slots.values()) {
            take(var.name.as_deref().unwrap_or_default());
        }
        for name in self
            .parameter_names
            .values()
            .chain(self.slot_names.values())
        {
            take(name);
        }
        let stated: HashSet<&str> = self.parked.iter().map(|p| p.name.as_str()).collect();
        for parked in &self.parked {
            let from = parked.value.as_str();
            // Something else the types name is called so (a parameter `v1`).
            let ambiguous =
                self.vars
                    .iter()
                    .any(|(ident, var)| var.name.is_some() && self.display(ident) == from)
                    || self.slots.iter().any(|(&offset, var)| {
                        self.shown_slot(offset, var).as_deref() == Some(from)
                    })
                    || function.iter().any(|line| {
                        line.tokens.iter().any(|token| {
                            let at = token.start as usize;
                            !matches!(token.kind, TokenKind::Local)
                                && line.text.get(at..at + usize::from(token.len)) == Some(from)
                                || matches!(token.entity, Some(EntityRef::Address { address })
                                    if self.function_name(address).as_deref() == Some(from)
                                        || self.set.global_name(address) == Some(from))
                        })
                    })
                    || !is_variable_alone(from, lines, settled.unwrap_or(edits));
            let kept = whole.map(|whole| whole.get(from));
            if kept.map_or(ambiguous, |name| name.is_none()) {
                continue;
            }
            let name = if let Some(name) = kept.flatten() {
                name.clone()
            } else if taken.contains(&parked.name) {
                let Some(free) = (2u32..)
                    .map(|number| format!("{}_{number}", parked.name))
                    .find(|other| !taken.contains(other) && !stated.contains(other.as_str()))
                else {
                    continue;
                };
                free
            } else {
                parked.name.clone()
            };
            taken.insert(name.clone());
            given.insert(from.to_owned(), name.clone());
            for (line, edits) in lines.iter().zip(&mut *edits) {
                for edit in edits.iter_mut() {
                    edit.text = renamed(&edit.text, from, &name);
                }
                let before = edits.len();
                for start in words(&line.text, from) {
                    let end = start + from.len();
                    if edits[..before]
                        .iter()
                        .any(|edit| edit.start < end && start < edit.end)
                    {
                        continue;
                    }
                    edits.push(LineEdit {
                        start,
                        end,
                        text: name.clone(),
                        kind: "variable",
                        was: from.to_owned(),
                    });
                }
                if edits.len() > before {
                    edits.sort_by_key(|edit| (edit.start, edit.end));
                }
            }
        }
        given
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decompile::origin::Basis;
    use crate::decompile::tokens::Token;

    /// A line whose words `v1` in `[v1]` are the text's variable.
    fn line(text: &str) -> SourceLine {
        let mut plain = String::new();
        let mut tokens = Vec::new();
        for (index, part) in text.split(['[', ']']).enumerate() {
            if index % 2 == 1 {
                tokens.push(Token {
                    start: plain.len() as u32,
                    len: part.len() as u16,
                    kind: TokenKind::Local,
                    origin: 0,
                    basis: Basis::Derived,
                    origin_truncated: false,
                    entity: None,
                    assumption: None,
                });
            }
            plain.push_str(part);
        }
        SourceLine {
            text: plain,
            tokens,
            source: None,
            call_sites: Vec::new(),
            stack_accesses: Vec::new(),
            frame_store: None,
        }
    }

    fn alone(text: &str, edit: Option<(&str, &str)>) -> bool {
        let line = line(text);
        let edits = edit
            .iter()
            .map(|(was, text)| {
                let start = line.text.find(was).unwrap();
                LineEdit {
                    start,
                    end: start + was.len(),
                    text: (*text).to_owned(),
                    kind: "type",
                    was: (*was).to_owned(),
                }
            })
            .collect();
        is_variable_alone("v1", &[line], &[edits])
    }

    #[test]
    fn a_word_that_is_or_may_be_something_else_is_not_the_variable() {
        assert!(alone("    [v1] = v12 + ([v1]);", None));
        assert!(alone("    [v1] = f(a);", Some(("v1", "int v1"))));
        // A member, a tag, a function, a label, a comment, a string.
        for text in [
            "    [v1] = p->v1;",
            "    [v1] = s.v1;",
            "    struct v1 *p = [v1];",
            "    [v1] = v1(a);",
            "    goto v1;",
            "v1:",
            "    f([v1] /* v1 */);",
            "    f([v1], \"v1\");",
        ] {
            assert!(!alone(text, None), "{text}");
        }
        // What an edit brings in: a global, a tag, an enumerator.
        assert!(!alone("    x = [v1] + g_10;", Some(("g_10", "v1"))));
        assert!(!alone("    x = [v1];", Some(("v1", "(struct v1 *)v1"))));
        assert!(!alone("    x = [v1] == 3;", Some(("v1 == 3", "v1 == v1"))));
        // A value the edit leaves out, and a tag in its place.
        assert!(!alone(
            "    uint32_t *p = [v1];",
            Some(("uint32_t *p = v1", "struct v1 *p = 0"))
        ));
    }
}
