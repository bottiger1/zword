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
pub(super) struct Shown {
    pub(super) text: String,
    /// Where each part starts, its edit, and where it starts in the line.
    parts: Vec<(usize, Option<usize>, usize)>,
}

pub(super) fn shown(line: &SourceLine, edits: &[LineEdit]) -> Shown {
    let mut out = Shown {
        text: String::new(),
        parts: Vec::new(),
    };
    let mut last = 0;
    for (index, edit) in overlaps::apart(&line.text, edits) {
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
    pub(super) fn place(&self, at: usize, line: &SourceLine) -> Option<usize> {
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

    /// Leaves out `from..to` of the text shown, where one part has it.
    pub(super) fn remove(
        &self,
        line: &SourceLine,
        edits: &mut Vec<LineEdit>,
        from: usize,
        to: usize,
    ) {
        let Some((start, edit, origin)) = self.part(from, to) else {
            return;
        };
        match edit {
            Some(index) => edits[index]
                .text
                .replace_range(from - start..to - start, ""),
            None => {
                let (from, to) = (origin + from - start, origin + to - start);
                edits.push(LineEdit {
                    start: from,
                    end: to,
                    text: String::new(),
                    kind: "enumerator",
                    was: line.text[from..to].to_owned(),
                });
            }
        }
    }

    /// Where the token at `at` of the line begins in the text shown: what
    /// an edit of it begins with where one replaces it.
    pub(super) fn start(&self, at: usize, line: &SourceLine, edits: &[LineEdit]) -> Option<usize> {
        let edited = self.parts.iter().find(|(_, edit, _)| {
            edit.is_some_and(|edit| edits[edit].start == at && edits[edit].end > at)
        });
        match edited {
            Some((start, ..)) => Some(*start),
            None => self.place(at, line),
        }
    }

    /// Where the name at `at` of the line begins in the text shown, behind
    /// what edits put before it.
    pub(super) fn name(&self, at: usize, line: &SourceLine, edits: &[LineEdit]) -> Option<usize> {
        let behind = self
            .parts
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, part)| {
                let end = self.parts.get(index + 1).map_or(self.text.len(), |p| p.0);
                let (start, edit, from) = *part;
                (edit.is_none() && from <= at && at < from + (end - start))
                    .then(|| start + at - from)
            });
        behind.or_else(|| self.start(at, line, edits))
    }

    /// Puts `new` where `range` of the text shown is, whichever parts have
    /// it. The changes of one line are made from the last to the first.
    pub(super) fn respell(
        &self,
        line: &SourceLine,
        edits: &mut Vec<LineEdit>,
        (from, to): (usize, usize),
        new: &str,
    ) {
        // Where several parts have it, the first gets what is new.
        let covered: Vec<(usize, usize, Option<usize>, usize)> = (self.parts.iter().enumerate())
            .filter_map(|(index, &(start, edit, origin))| {
                let end = self.parts.get(index + 1).map_or(self.text.len(), |p| p.0);
                let (one, two) = (from.max(start), to.min(end));
                let has = one < two || from == to && start <= from && from < end;
                has.then_some((one - start, two - start, edit, origin))
            })
            .collect();
        for (place, (one, two, edit, origin)) in covered.into_iter().enumerate().rev() {
            let new = if place == 0 { new } else { "" };
            match edit {
                Some(index) => edits[index].text.replace_range(one..two, new),
                None => edits.push(LineEdit {
                    start: origin + one,
                    end: origin + two,
                    text: new.to_owned(),
                    kind: "integer",
                    was: line.text[origin + one..origin + two].to_owned(),
                }),
            }
        }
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
        let calls = self.referring(line);
        if result.is_none() && names.is_empty() && calls.is_empty() {
            return true;
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
        let shown = shown(line, edits);
        if calls.is_empty()
            && !names.iter().any(|name| shown.text.contains(name.as_str()))
            && !(result.is_some() && shown.text.contains("return "))
        {
            return true;
        }
        let Some(code) = operand::code(&shown.text) else {
            return names.is_empty() && result.is_none();
        };
        // Where the object itself stands: in an argument of a reference.
        let mut objects = Vec::new();
        let mut changes: Vec<Change> = Vec::new();
        for (from, to, ty) in self.passed_on(&calls, line, &shown) {
            // A parameter that is a reference, and what a call returns by
            // reference, are the object.
            let within = if names.iter().any(|name| *name == code[from..to]) {
                self.place(&code[from..to])
                    .and_then(|own| self.referred(&own))
                    .and_then(|own| {
                        let within = self.at_start(&own, &ty, false, 0)?;
                        (within.is_empty() || self.is_written_as(&own, &within, &ty))
                            .then_some(within)
                    })
            } else {
                self.call_object(&calls, line, &shown, &code, (from, to), &ty)
            };
            if let Some(within) = within {
                objects.push((from, to));
                if !within.is_empty() {
                    changes.push((to, to, within));
                }
            } else {
                changes.extend(self.object(&code, from, to, &ty, false));
            }
        }
        // A result that is a reference: `&f(x)` is the address the text
        // has, a pointer to C, so what computes with it takes it as the
        // number it is there: `(uint64_t)&f(x) + 8`.
        let mut taken: Vec<Change> = Vec::new();
        for call in &calls {
            let Some(object) = call.signature.ret.as_ref().and_then(|ty| self.referred(ty)) else {
                continue;
            };
            let Some(at) = shown.place(call.at, line) else {
                continue;
            };
            let Some(open) = shown
                .place(call.after, line)
                .filter(|&open| code[open..].starts_with('('))
            else {
                continue;
            };
            let returned = result.as_ref().is_some_and(|result| {
                self.canonical(result, 0) == self.canonical(&object, 0)
                    && returned_value(&code).is_some_and(|(from, to)| {
                        from == at && operand::operators(&code, from, to).is_empty()
                    })
            });
            if returned {
                objects.push(returned_value(&code).unwrap_or((at, at)));
            } else {
                let Ok(Some((_, close))) = operand::enclosing(&code, open + 1, open + 1) else {
                    continue;
                };
                let end = close + 1;
                // Passed on as the object it is.
                if objects.contains(&(call_start(&code, at), end)) {
                    continue;
                }
                // `f(x)->m = 1;` begins with the call and is not only one.
                if code[end..].starts_with("->") {
                    taken.push((end, end + 2, ".".to_owned()));
                } else if code[end..].starts_with('[') {
                    taken.push((at, at, "(&".to_owned()));
                    taken.push((end, end, ")".to_owned()));
                } else if !whole_statement(&code[..at]) {
                    let start = call_start(&code, at);
                    let address = if value::reaches_arithmetic(&code, start, end) {
                        format!("{INTEGER_CAST}&")
                    } else {
                        "&".to_owned()
                    };
                    taken.push((start, start, address));
                }
            }
        }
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
            if objects.contains(&(from, to)) {
                // What a call that returns a reference gives.
            } else if (choice || all.is_empty())
                && arms.iter().all(|&(from, to)| named(&code[from..to]))
            {
                objects.extend(arms);
            } else {
                changes.extend(self.object(&code, from, to, result, true));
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
        // The last first, so those before keep their places; what goes in at
        // one place is one change, a call's `&` next to the call.
        changes.append(&mut taken);
        changes.sort_by_key(|(start, end, _)| (*start, *end));
        changes.dedup_by(|next, before| {
            let one = before.0 == before.1 && (next.0, next.1) == (before.0, before.1);
            if one {
                before.2.push_str(&next.2);
            }
            one
        });
        // Of two that overlap, the second would be made where the first has
        // moved the text.
        if changes.windows(2).any(|two| two[1].0 < two[0].1) {
            return names.is_empty() && result.is_none();
        }
        if names.is_empty()
            && result.is_none()
            && changes
                .iter()
                .any(|&(from, to, _)| shown.part(from, to).is_none())
        {
            return true;
        }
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

    /// The calls of the line whose callee's prototype takes or returns a
    /// reference.
    fn referring(&self, line: &SourceLine) -> Vec<Referring> {
        line.tokens
            .iter()
            .filter_map(|token| {
                let signature = self.callee_signature(called(token)?)?;
                let refers = signature
                    .params
                    .iter()
                    .map(|(_, ty)| ty)
                    .chain(&signature.ret)
                    .any(|ty| self.referred(ty).is_some());
                let at = token.start as usize;
                refers.then_some(Referring {
                    at,
                    after: at + usize::from(token.len),
                    signature,
                })
            })
            .collect()
    }

    /// The arguments of `calls` that a callee's prototype takes as
    /// references, in the text shown, and what they refer to.
    fn passed_on(
        &self,
        calls: &[Referring],
        line: &SourceLine,
        shown: &Shown,
    ) -> Vec<(usize, usize, Ty)> {
        let mut out = Vec::new();
        for Referring {
            after, signature, ..
        } in calls
        {
            let Some(spans) = self.listed_arguments(&line.text, *after) else {
                continue;
            };
            for (index, (_, ty)) in signature.params.iter().enumerate() {
                if let Some(ty) = self.referred(ty)
                    && let Some(&(from, to)) = self
                        .printed_position(signature, index)
                        .and_then(|position| spans.get(position))
                    && let Some(from) = shown.place(from, line)
                    && let Some(to) = shown.place(to, line)
                    && from < to
                    // A comment is no part of the argument.
                    && let Some(code) = operand::code(&shown.text[from..to])
                {
                    let lead = code.len() - code.trim_start().len();
                    let end = code.trim_end().len();
                    if lead < end {
                        out.push((from + lead, from + end, ty));
                    }
                }
            }
        }
        out
    }

    /// The argument at `from..to` of `code`, an address, as the `ty` there:
    /// `*p`, `a.b` for `&a.b`, else `*(T *)` of it. `bases` as for
    /// [`Self::at_start`].
    fn object(&self, code: &str, from: usize, to: usize, ty: &Ty, bases: bool) -> Vec<Change> {
        let value = &code[from..to];
        if value == "?" {
            return Vec::new();
        }
        let single = operand::operators(code, from, to).is_empty();
        if single
            && let Some(place) = value.strip_prefix('&')
            && let Some(object) = self.object_from(place, ty, bases)
            && (bases || object == place || self.place_is_written_as(&object, ty))
        {
            let (first, kept) = match object.strip_prefix('*') {
                Some(pointer) => ("*", pointer),
                None => ("", object.as_str()),
            };
            let mut changes = vec![(from, from + 1, first.to_owned())];
            match kept.strip_prefix(place) {
                Some("") => {}
                Some(within) => changes.push((to, to, within.to_owned())),
                // Each on its own: the parts of a place come from several
                // edits.
                None => changes
                    .extend((from + 1 + kept.len()..to).map(|at| (at, at + 1, String::new()))),
            }
            return changes;
        }
        if single
            && let Some(Ty::Pointer { to: object, .. }) =
                self.place(value).map(|ty| self.strip(&ty))
            && let Some(within) = self.at_start(&object, ty, bases, 0)
            && (bases || within.is_empty() || self.is_written_as(&object, &within, ty))
        {
            // `*p`, or the member `p->m` that is at its start.
            return match within.strip_prefix('.') {
                Some(member) => vec![(to, to, format!("->{member}"))],
                None => vec![(from, from, "*".to_owned())],
            };
        }
        let pointer = Ty::Pointer {
            to: Box::new(ty.clone()),
            size: self.abi.pointer_size,
            reference: false,
        };
        let cast = format!("*({})", c::render(&pointer, ""));
        if single {
            vec![(from, from, cast)]
        } else {
            vec![(from, from, cast + "("), (to, to, ")".to_owned())]
        }
    }

    /// How the object of type `ty` that begins where the place `place` does
    /// is spelled: `a.b`, the member `a.b.c` at its start, or `a` where `b`
    /// is at the start of `a`.
    fn object_from(&self, place: &str, ty: &Ty, bases: bool) -> Option<String> {
        let mut place = place;
        loop {
            let found = self.place(place)?;
            if let Some(within) = self.at_start(&found, ty, bases, 0) {
                return Some(format!("{place}{within}"));
            }
            if let Some(array) = place.strip_suffix("[0]") {
                let array_type = self.place(array).map(|ty| self.strip(&ty));
                if !matches!(array_type, Some(Ty::Array { .. })) {
                    return None;
                }
                place = array;
                continue;
            }
            let dot = place.rfind(|c: char| !word(c))? + 1;
            let member = &place[dot..];
            let before = &place[..dot];
            if let Some(pointer) = before.strip_suffix("->") {
                let Some(Ty::Pointer { to, .. }) = self.place(pointer).map(|ty| self.strip(&ty))
                else {
                    return None;
                };
                let first = self.first_member(&*self.aggregate(&to)?, member, 0)?;
                return (first && self.at_start(&to, ty, bases, 0).as_deref() == Some(""))
                    .then(|| format!("*{pointer}"));
            }
            place = before.strip_suffix('.')?;
            let whole = self.aggregate(&self.place(place)?)?;
            if !self.first_member(&whole, member, 0)? {
                return None;
            }
        }
    }

    /// Whether the member `name` that [`Self::member_named`] finds in `def`
    /// begins where the object does.
    fn first_member(&self, def: &TypeDef, name: &str, depth: usize) -> Option<bool> {
        if let Some(field) = def.fields.iter().find(|field| field.name == name) {
            return Some(field.offset == 0 && field.bits.is_none());
        }
        if depth > 16 {
            return None;
        }
        (def.fields.iter())
            .filter(|field| field.name.starts_with("__base_"))
            .find_map(|field| {
                let base = self.aggregate(&field.ty)?;
                Some(self.first_member(&base, name, depth + 1)? && field.offset == 0)
            })
    }

    /// What of an object of type `found` a reference to `ty` takes that has
    /// the object's address: nothing to add where it is one or `ty` is its
    /// base, `.m` where the member `m` is one. An object of a derived class
    /// stands for its base only with `bases`: as an argument it is what C++
    /// chooses the function by, and an overload for the derived class need
    /// not be in the debug information. A member of a base stands only where
    /// the class has no other of the name.
    fn at_start(&self, found: &Ty, ty: &Ty, bases: bool, depth: usize) -> Option<String> {
        if self.canonical(found, 0) == self.canonical(ty, 0) {
            return Some(String::new());
        }
        if depth > 16 || self.aggregate(ty).is_none() {
            return None;
        }
        let def = self.aggregate(found)?;
        (def.fields.iter())
            .filter(|field| field.offset == 0 && field.bits.is_none())
            .find_map(|field| {
                let within = self.at_start(&field.ty, ty, bases, depth + 1)?;
                if field.name.starts_with("__base_") {
                    let member = within.trim_start_matches('.').split('.').next()?;
                    let stands = if member.is_empty() {
                        bases
                    } else {
                        self.one_member(&def, member)
                    };
                    return stands.then_some(within);
                }
                (!field.name.is_empty() && field.name.bytes().all(|b| word(b.into())))
                    .then(|| format!(".{}{within}", field.name))
            })
    }

    /// Where the argument `from..to` of the text shown is one of `calls`
    /// that returns a reference: what of its object a reference to `ty`
    /// takes ([`Self::at_start`]).
    fn call_object(
        &self,
        calls: &[Referring],
        line: &SourceLine,
        shown: &Shown,
        code: &str,
        (from, to): (usize, usize),
        ty: &Ty,
    ) -> Option<String> {
        calls.iter().find_map(|call| {
            let at = shown.place(call.at, line)?;
            let open = shown.place(call.after, line)?;
            let returned = self.referred(call.signature.ret.as_ref()?)?;
            if call_start(code, at) != from || !code[open..].starts_with('(') {
                return None;
            }
            let (_, close) = operand::enclosing(code, open + 1, open + 1).ok()??;
            let within = (close + 1 == to).then(|| self.at_start(&returned, ty, false, 0))??;
            self.is_written_as(&returned, &within, ty).then_some(within)
        })
    }

    /// Whether what `within` (`.a.b`, or nothing) names of an object of type
    /// `object` is, as C++ takes it, of the type `ty`: the class, `const` and
    /// `volatile`, each known. Of anything else a function for another type
    /// may be the one called.
    fn is_written_as(&self, object: &Ty, within: &str, ty: &Ty) -> bool {
        let Some(place) = self.written_from(object.clone(), within) else {
            return false;
        };
        self.qualifiers(ty).is_some_and(|(constant, volatile)| {
            place.constant == Some(constant) && place.volatile == volatile
        }) && self
            .unqualified(ty, 0)
            .is_some_and(|ty| self.unqualified(&place.ty, 0) == Some(ty))
    }

    /// [`Self::is_written_as`] of the place `text` names: `a.b`, `*p`.
    fn place_is_written_as(&self, text: &str, ty: &Ty) -> bool {
        if let Some(pointer) = text.strip_prefix('*') {
            return matches!(
                self.place(pointer).map(|own| self.strip(&own)),
                Some(Ty::Pointer { to, .. }) if self.is_written_as(&to, "", ty)
            );
        }
        self.variable(text)
            .is_some_and(|(own, rest)| self.is_written_as(&own, rest, ty))
    }

    /// `ty` without the qualifiers and names of its own, as C++ tells types
    /// apart: with those of what it points to. None where a part of it is not
    /// known.
    fn unqualified(&self, ty: &Ty, depth: usize) -> Option<Ty> {
        if depth > 8 {
            return None;
        }
        let inner = |ty: &Ty| {
            let (is_const, is_volatile) = self.qualifiers(ty)?;
            Some(Box::new(Ty::Qualified {
                ty: Box::new(self.unqualified(ty, depth + 1)?),
                is_const,
                is_volatile,
            }))
        };
        Some(match self.strip(ty) {
            Ty::Pointer {
                to,
                size,
                reference,
            } => Ty::Pointer {
                to: inner(&to)?,
                size,
                reference,
            },
            Ty::Array { of, count } => Ty::Array {
                of: inner(&of)?,
                count: Some(count?),
            },
            Ty::Unknown { .. }
            | Ty::Named {
                kind: DefKind::Typedef,
                ..
            } => return None,
            Ty::Named { kind, name } if !self.is_one_type(kind, &name) => return None,
            other => other,
        })
    }

    /// Whether the name stands for one type of the source. Two definitions
    /// that look alike are one here where they have no name of their own
    /// (`typedef struct { int n; } A;`, and the same as `B`), or that of an
    /// unnamed namespace, which each file has for itself, or a number as a
    /// template argument, whose type the name does not say (`U<1>` for
    /// `U<1L>` too).
    fn is_one_type(&self, kind: DefKind, name: &str) -> bool {
        let unnamed = [
            "(anonymous",
            "`anonymous",
            "<unnamed-",
            "<lambda",
            "{lambda",
        ];
        // `U<1>`, `U<int,1>`, `U<-1>`.
        let number = name.match_indices(['<', ',']).any(|(at, _)| {
            let argument = name[at + 1..].trim_start_matches([' ', '-']);
            argument.starts_with(|c: char| c.is_ascii_digit())
        });
        !number
            && !unnamed.iter().any(|part| name.contains(part))
            && self
                .resolvers
                .lookup(kind, name)
                .is_none_or(|def| !def.anonymous)
    }

    /// Whether an object of type `ty` is `const` and whether it is
    /// `volatile`, by a typedef's name or as an array of such too.
    pub(super) fn qualifiers(&self, ty: &Ty) -> Option<(bool, bool)> {
        let mut ty = ty.clone();
        let (mut constant, mut volatile) = (false, false);
        for _ in 0..32 {
            ty = match ty {
                Ty::Qualified {
                    ty,
                    is_const,
                    is_volatile,
                } => {
                    constant |= is_const;
                    volatile |= is_volatile;
                    *ty
                }
                Ty::Array { of, .. } => *of,
                Ty::Named {
                    kind: DefKind::Typedef,
                    name,
                } => self.resolvers.lookup(DefKind::Typedef, &name)?.target?,
                Ty::Unknown { .. } => return None,
                _ => return Some((constant, volatile)),
            };
        }
        None
    }

    /// The declared type of the variable or member `text` names in the text
    /// shown: `p`, `p->a.b[2]`.
    pub(super) fn place(&self, text: &str) -> Option<Ty> {
        let (ty, rest) = self.variable(text)?;
        self.place_from(ty, rest)
    }

    /// The type of the variable `text` begins with, and what follows it.
    fn variable<'t>(&self, text: &'t str) -> Option<(Ty, &'t str)> {
        let (name, rest) = text.split_at(name_end(text.as_bytes(), 0));
        // On some lines `vars` has less than the declaration says.
        let by_line = self
            .by_line
            .iter()
            .find(|ident| self.display(ident) == name);
        if let Some(declared) = by_line.and_then(|ident| self.retyped.get(ident)) {
            return Some((declared.ty.clone(), rest));
        }
        let mut found = self
            .vars
            .iter()
            .filter(|(ident, _)| self.own_declaration(ident) && self.display(ident) == name);
        let ty = found.next()?.1.ty.clone();
        if found.next().is_some() {
            return None;
        }
        Some((ty, rest))
    }

    /// The type of what `rest` (`->a.b[2]`) names of an object of type `ty`.
    pub(super) fn place_from(&self, ty: Ty, rest: &str) -> Option<Ty> {
        self.written_from(ty, rest).map(|place| place.ty)
    }

    /// [`Self::place_from`], with the qualifiers the place has as C++ writes
    /// it: its own and those of what it is a part of.
    fn written_from(&self, mut ty: Ty, mut rest: &str) -> Option<Written> {
        let known = |ty: &Ty| match self.qualifiers(ty) {
            Some((constant, volatile)) => (Some(constant), volatile),
            None => (None, false),
        };
        let (mut constant, mut volatile) = known(&ty);
        while !rest.is_empty() {
            if rest.starts_with('[') {
                let close = operand::enclosing(rest, 1, 1).ok()??.1;
                ty = match self.strip(&ty) {
                    Ty::Array { of, .. } => *of,
                    Ty::Pointer { to, .. } => {
                        (constant, volatile) = known(&to);
                        *to
                    }
                    _ => return None,
                };
                rest = &rest[close + 1..];
                continue;
            }
            if let Some(after) = rest.strip_prefix("->") {
                let Ty::Pointer { to, .. } = self.strip(&ty) else {
                    return None;
                };
                ty = *to;
                (constant, volatile) = known(&ty);
                rest = after;
            } else {
                rest = rest.strip_prefix('.')?;
            }
            let length = name_end(rest.as_bytes(), 0);
            let member = self.member_named(&*self.aggregate(&ty)?, &rest[..length], 0)?;
            ty = member;
            // A member of a `const` object is one unless it is `mutable`,
            // which no debug information says.
            let own = known(&ty);
            constant = match (own.0, constant) {
                (Some(true), _) => Some(true),
                (Some(false), Some(false)) => Some(false),
                _ => None,
            };
            volatile |= own.1;
            rest = &rest[length..];
        }
        Some(Written {
            ty,
            constant,
            volatile,
        })
    }

    /// The type of the member of `def` called `name`, or of the one base
    /// that has it. A bit-field has none of its own.
    fn member_named(&self, def: &TypeDef, name: &str, depth: usize) -> Option<Ty> {
        if let Some(field) = def
            .fields
            .iter()
            .find(|field| crate::ident::display(&field.name) == name)
        {
            return field.bits.is_none().then(|| field.ty.clone());
        }
        if depth > 16 {
            return None;
        }
        let mut found = (def.fields.iter())
            .filter(|field| field.name.starts_with("__base_"))
            .filter_map(|field| self.member_named(&*self.aggregate(&field.ty)?, name, depth + 1));
        let ty = found.next()?;
        found.next().is_none().then_some(ty)
    }
}

/// A call whose callee takes or returns a reference.
struct Referring {
    at: usize,
    after: usize,
    signature: Signature,
}

/// A place as C++ writes it: its declared type, and whether it is `const`
/// (None where that is not known) and `volatile`.
struct Written {
    ty: Ty,
    constant: Option<bool>,
    volatile: bool,
}

/// Whether what follows `before` is a statement of its own, whose value
/// goes nowhere.
fn whole_statement(before: &str) -> bool {
    let before = before.trim();
    if before.is_empty() || before.ends_with([';', '{', '}']) || before.ends_with("else") {
        return true;
    }
    // `if (...) f(x);`, not the argument or the operand of a cast.
    ["if (", "for (", "while ("].iter().any(|word| {
        before.strip_prefix(word).is_some_and(|rest| {
            let mut depth = 1usize;
            rest.char_indices()
                .find(|(_, c)| {
                    match c {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                })
                .is_some_and(|(at, _)| at + 1 == rest.len())
        })
    })
}

/// The value the `return` of a line gives.
pub(super) fn returned_value(code: &str) -> Option<(usize, usize)> {
    let from = return_keyword(code)? + "return".len();
    let to = from + code[from..].find(';')?;
    let value = &code[from..to];
    let start = to - value.trim_start().len();
    let end = from + value.trim_end().len();
    (start < end).then_some((start, end))
}
