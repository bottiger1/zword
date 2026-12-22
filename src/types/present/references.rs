//! C++ references under a prototype that declares them.
//!
//! The stored text has the address in a parameter's register and computes
//! with it. Under `T &a` the name is the object, so the address is `&a`:
//! `a->f` is shown as `a.f`, `*a` as `a`, `a[i]` as `(&a)[i]` and any other
//! use as `&a`. A callee that takes a reference itself is given `a`. What
//! gives the register another address cannot be spelled: the stored header
//! stays, as for any parameter the prototype does not declare as the text
//! uses it.

use super::*;

/// One change of the text shown: the range of it, and what stands there.
type Change = (usize, usize, String);

/// The text of a line with its edits, and where each part comes from.
struct Shown {
    text: String,
    /// Where each part starts, its edit, and where it starts in the line.
    parts: Vec<(usize, Option<usize>, usize)>,
}

fn shown(line: &SourceLine, edits: &[LineEdit]) -> Shown {
    let mut out = Shown {
        text: String::new(),
        parts: Vec::new(),
    };
    let mut last = 0;
    for (index, edit) in edits.iter().enumerate() {
        out.parts.push((out.text.len(), None, last));
        out.text.push_str(&line.text[last..edit.start]);
        out.parts.push((out.text.len(), Some(index), 0));
        out.text.push_str(&edit.text);
        last = edit.end;
    }
    out.parts.push((out.text.len(), None, last));
    out.text.push_str(&line.text[last..]);
    out
}

impl Shown {
    /// Where the line's `at` stands in the text shown; None inside an edit.
    fn place(&self, at: usize, line: &SourceLine) -> Option<usize> {
        self.parts
            .iter()
            .enumerate()
            .filter(|(_, (_, edit, _))| edit.is_none())
            .find_map(|(index, &(start, _, from))| {
                let end = self.parts.get(index + 1).map_or(self.text.len(), |p| p.0);
                (from <= at && at <= from + (end - start) && at <= line.text.len())
                    .then(|| start + at - from)
            })
    }

    /// The part the range `from..to` is whole in.
    fn part(&self, from: usize, to: usize) -> Option<(usize, Option<usize>, usize)> {
        self.parts.iter().enumerate().find_map(|(index, &part)| {
            let end = self.parts.get(index + 1).map_or(self.text.len(), |p| p.0);
            (part.0 <= from && to <= end && from < end).then_some(part)
        })
    }
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// How the text shows the address in the name at `start..end` of `code`:
/// the changes; None where the name is given another address, or its own
/// is taken.
fn spelled(code: &str, start: usize, end: usize) -> Option<Vec<Change>> {
    let name = &code[start..end];
    let (before, after) = (&code[..start], &code[end..]);
    if after.starts_with("->") {
        return Some(vec![(end, end + 2, ".".to_owned())]);
    }
    if after.starts_with('(') {
        // The function itself.
        return Some(Vec::new());
    }
    if after.starts_with('[') {
        return Some(vec![(start, end, format!("(&{name})"))]);
    }
    let taken = before.ends_with('&') && !before.ends_with("&&");
    let stepped = ["++", "--"]
        .iter()
        .any(|step| after.starts_with(step) || before.ends_with(step));
    if taken || stepped {
        return None;
    }
    if unary_star(before) {
        return Some(vec![(start - 1, start, String::new())]);
    }
    if after.trim_start().starts_with("= ")
        || pointer_use(code, start, end) == Some(PointerUse::Updated)
    {
        return None;
    }
    Some(vec![(start, end, format!("&{name}"))])
}

impl Context<'_> {
    /// The type `ty` refers to, where it is a reference.
    fn referred(&self, ty: &Ty) -> Option<Ty> {
        match self.strip(ty) {
            Ty::Pointer {
                to,
                reference: true,
                ..
            } => Some(*to),
            _ => None,
        }
    }

    /// The names the prototype shown declares as references.
    pub(super) fn reference_names(&self, signature: &Signature) -> Vec<String> {
        self.parameter_registers(signature)
            .into_iter()
            .filter(|(_, index)| self.referred(&signature.params[*index].1).is_some())
            .map(|(register, _)| self.display(register))
            .collect()
    }

    /// Shows the references of the prototype as the objects they are: the
    /// parameters `names`, and under `result` what the function returns.
    /// False where the text cannot be spelled so.
    pub(super) fn references(
        &self,
        line: &SourceLine,
        edits: &mut Vec<LineEdit>,
        names: &[String],
        result: Option<&Ty>,
    ) -> bool {
        if line.text.starts_with("//") {
            return true;
        }
        let result = result.and_then(|ty| self.referred(ty));
        if result.is_none() && names.is_empty() {
            return true;
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
        let shown = shown(line, edits);
        if !names.iter().any(|name| shown.text.contains(name.as_str()))
            && !(result.is_some() && shown.text.contains("return "))
        {
            return true;
        }
        let Some(code) = operand::code(&shown.text) else {
            return false;
        };
        // Where the object itself stands: in an argument of a reference.
        let mut objects = self.passed_on(line, &shown);
        let mut changes: Vec<Change> = Vec::new();
        let named = |text: &str| names.iter().any(|name| name == text);
        if let Some(result) = &result
            && let Some((from, to)) = returned_value(&code)
        {
            let all = operand::operators(&code, from, to);
            let mut arms = Vec::new();
            let mut at = from;
            let mut choice = !all.is_empty();
            for operator in &all {
                match operator.text {
                    "?" => at = operator.end(),
                    ":" => {
                        arms.push((at, operator.at));
                        at = operator.end();
                    }
                    _ if operator.precedence() > operand::CONDITION && at == from => {}
                    _ => choice = false,
                }
            }
            arms.push((at, to));
            let trim = |(from, to): (usize, usize)| {
                let to = from + code[from..to].trim_end().len();
                (to - code[from..to].trim_start().len(), to)
            };
            let arms: Vec<(usize, usize)> = arms.into_iter().map(trim).collect();
            if (choice || all.is_empty()) && arms.iter().all(|&(from, to)| named(&code[from..to])) {
                objects.extend(arms);
            } else if all.is_empty()
                && code[from..to].starts_with('&')
                && !named(&code[from + 1..to])
            {
                changes.push((from, from + 1, String::new()));
            } else {
                let value = &code[from..to];
                let same = self.own_declaration(value)
                    && self.vars.get(value).is_some_and(|var| {
                        matches!(self.strip(&var.ty), Ty::Pointer { to, .. }
                            if self.canonical(&to, 0) == self.canonical(result, 0))
                    });
                let pointer = Ty::Pointer {
                    to: Box::new(result.clone()),
                    size: self.abi.pointer_size,
                    reference: false,
                };
                let (open, close) = match (same, all.is_empty()) {
                    (true, _) => ("*".to_owned(), ""),
                    (_, true) => (format!("*({})", c::render(&pointer, "")), ""),
                    _ => (format!("*({})(", c::render(&pointer, "")), ")"),
                };
                changes.push((from, from, open));
                if !close.is_empty() {
                    changes.push((to, to, close.to_owned()));
                }
            }
        }
        for name in names {
            for (start, _) in code.match_indices(name.as_str()) {
                let end = start + name.len();
                let member = code[..start].ends_with("->")
                    || code[..start].ends_with('.') && !code[..start].ends_with("...");
                if code[..start].ends_with(word)
                    || code[end..].starts_with(word)
                    || member
                    || objects.contains(&(start, end))
                {
                    continue;
                }
                // The address, returned as an integer.
                if self.integer_result.is_some() && returned_value(&code) == Some((start, end)) {
                    changes.push((start, end, format!("(uint64_t)&{name}")));
                    continue;
                }
                match spelled(&code, start, end) {
                    Some(found) => changes.extend(found),
                    None => return false,
                }
            }
        }
        // The last first, so those before keep their places.
        changes.sort_by_key(|(start, end, _)| (*start, *end));
        for (from, to, new) in changes.into_iter().rev() {
            let Some((start, edit, origin)) = shown.part(from, to) else {
                return false;
            };
            match edit {
                Some(index) => {
                    edits[index]
                        .text
                        .replace_range(from - start..to - start, &new);
                }
                None => {
                    let (from, to) = (origin + from - start, origin + to - start);
                    edits.push(LineEdit {
                        start: from,
                        end: to,
                        text: new,
                        kind: "reference",
                        was: line.text[from..to].to_owned(),
                    });
                }
            }
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
        true
    }

    /// The arguments of the line's calls that a callee's prototype takes as
    /// references, in the text shown.
    fn passed_on(&self, line: &SourceLine, shown: &Shown) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for token in &line.tokens {
            let Some(signature) = called(token).and_then(|address| self.callee_signature(address))
            else {
                continue;
            };
            let after = token.start as usize + usize::from(token.len);
            let Some(spans) = call_arguments(&line.text, after) else {
                continue;
            };
            for (index, &(from, to)) in spans.iter().enumerate() {
                let reference = index < signature.params.len()
                    && flow::Stated::param(self, &signature, index, spans.len())
                        .is_some_and(|ty| self.referred(&ty).is_some());
                if reference
                    && let Some(from) = shown.place(from, line)
                    && let Some(to) = shown.place(to, line)
                    && from < to
                {
                    let text = &shown.text[from..to];
                    let lead = text.len() - text.trim_start().len();
                    out.push((from + lead, from + text.trim_end().len()));
                }
            }
        }
        out
    }
}

/// The value the `return` of a line gives.
fn returned_value(code: &str) -> Option<(usize, usize)> {
    let from = return_keyword(code)? + "return".len();
    let to = from + code[from..].find(';')?;
    let value = &code[from..to];
    let start = to - value.trim_start().len();
    let end = from + value.trim_end().len();
    (start < end).then_some((start, end))
}
