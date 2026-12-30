//! Pointers the code takes as they are where C++ would move them.
//!
//! C++ converts a pointer to a class to one to its second base by adding the
//! base's offset, and says nothing: `feed(d)`, `return d;`, `h->t = d;` and
//! `(struct Tag *)d` all do. The code of the text adds nothing there, or the
//! text would show the sum, so the pointer goes through a `void *`:
//! `feed((struct Tag *)(void *)d)`.
//!
//! Of several functions of one name C++ takes the one whose parameters are
//! nearest to the arguments. Where that need not be the callee, the pointer
//! is converted to what the callee takes: `feed((struct Animal *)d)`. So is a
//! variable of the type a PDB has for it, where the place takes a pointer to
//! something else or a number.

use super::references::{Shown, shown};
use super::{
    Context, DefKind, Encoding, INTEGER_CAST, LineEdit, Signature, SourceLine, Ty, TypeDef,
    call_arguments, called, globals, in_name, name_end, name_start, stack, unary_star,
};
use crate::classes::fields;
use crate::types::c::{self, Resolver};
use crate::types::operand;

/// The most classes looked at for one relation.
const MAX_CLASSES: usize = 256;

/// A call of the line: where its name begins and its list opens in the text
/// shown, and what it returns.
struct Call {
    from: usize,
    open: usize,
    ret: Option<Ty>,
}

/// What one class is to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Base {
    /// A base that begins it.
    Begins,
    /// A base behind its start.
    Behind,
    /// Maybe a virtual base, of which the types say nothing.
    Hidden,
    Not,
}

/// How a pointer is given to a parameter: as it is, as one to a base, as a
/// `void *`.
#[derive(Clone, Copy)]
enum Taken {
    Same,
    Base,
    Void,
}

/// A span of the text that is given to a place of the type, and what other
/// functions of the callee's name take there.
type Given = (usize, usize, Ty, Vec<Ty>);

impl Context<'_> {
    /// Puts the conversions that keep an address in `line`. `result` is what
    /// the header shown declares to be returned.
    pub(super) fn keep_addresses(
        &self,
        line: &SourceLine,
        edits: &mut Vec<LineEdit>,
        result: Option<&Ty>,
    ) {
        if line.text.starts_with("//") {
            return;
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
        let shown = shown(line, edits);
        let Some(code) = operand::code(&shown.text) else {
            return;
        };
        let (calls, mut given) = self.arguments_given(line, &shown, edits);
        for (at, _) in code.match_indices(" = ") {
            let (from, to) = region(&code, at + 1);
            let left = statement(&code[from..to]) + from;
            let Some(before) = code.get(left..at) else {
                continue;
            };
            let left = before.rfind(" = ").map_or(left, |last| left + last + 3);
            if let Some(ty) = self.stored_as(&code, left, at, &calls) {
                given.push((at + 3, to, ty, Vec::new()));
            }
        }
        if let Some(ty) = result
            && let Some((from, to)) = super::references::returned_value(&code)
        {
            given.push((from, to, ty.clone(), Vec::new()));
        }
        let mut changes: Vec<(usize, String)> = Vec::new();
        let mut gone: Vec<(usize, usize)> = Vec::new();
        for (from, to, ty, others) in given {
            let arms = arms(&code, from, to);
            // C++ converts neither an integer to a pointer nor a pointer to an
            // integer: beside one the other arms are the pointer taken, too.
            let whole = |&(from, to): &(usize, usize)| self.integer_word(&code, from, to, &calls);
            if arms.len() > 1 && arms.iter().any(whole) {
                // One of no known type leaves the choice as it is.
                let known = |arm: &(usize, usize)| {
                    whole(arm)
                        || is_zero(&code, *arm)
                        || (self.value_type(&code, arm.0, arm.1, &calls, 0))
                            .is_some_and(|own| matches!(self.strip(&own), Ty::Pointer { .. }))
                };
                if matches!(
                    self.strip(&ty),
                    Ty::Pointer {
                        reference: false,
                        ..
                    }
                ) && arms.iter().all(known)
                {
                    let cast = format!("({})", c::render(&self.strip(&ty), ""));
                    for arm in arms {
                        let own = self.value_type(&code, arm.0, arm.1, &calls, 0);
                        let moved = own.as_ref().is_some_and(|own| self.moved(own, &ty));
                        if code[arm.0..].starts_with(&cast) || is_zero(&code, arm) {
                            continue;
                        }
                        if self.address_word(&code, arm, &calls) {
                            // The conversion to a number goes, not two of
                            // them.
                            gone.push((arm.0, arm.0 + INTEGER_CAST.len()));
                            let text = &code[arm.0 + INTEGER_CAST.len()..arm.1];
                            if !(text.starts_with('"') && cast == "(const char *)") {
                                changes.push((arm.0, cast.clone()));
                            }
                        } else if moved {
                            convert(&code, arm, cast.clone() + "(void *)", &mut changes);
                        } else if own.is_some_and(|own| !self.given_as_it_is(&own, &ty))
                            || whole(&arm)
                        {
                            convert(&code, arm, cast.clone(), &mut changes);
                        }
                    }
                }
                continue;
            }
            let object = match &ty {
                Ty::Pointer {
                    to,
                    reference: true,
                    ..
                } => Some(self.pointer_to(self.strip(to))),
                _ => None,
            };
            let owns: Vec<Option<Ty>> = (arms.iter())
                .map(|&(from, to)| self.value_type(&code, from, to, &calls, 0))
                .collect();
            let apart = object.is_none() && self.no_common_type(&owns);
            for ((from, to), own) in arms.into_iter().zip(owns) {
                if let Some(ty) = &object {
                    // An object given for a reference: its address is taken.
                    if own.is_some_and(|own| self.moved(&self.pointer_to(own), ty))
                        && operand::operators(&code, from, to).is_empty()
                    {
                        let cast = format!("({})(void *)", c::render(ty, ""));
                        if code[from..].starts_with('*') {
                            changes.push((from + 1, cast));
                        } else {
                            changes.push((from, format!("*{cast}&")));
                        }
                    }
                } else if let Some(own) = own {
                    if self.record_typed.contains(code[from..to].trim())
                        && matches!(own, Ty::Pointer { .. })
                        && matches!(self.strip(&ty), Ty::Base { size: 8, encoding, .. }
                            if matches!(encoding, Encoding::Signed | Encoding::Unsigned))
                    {
                        changes.push((from, INTEGER_CAST.to_owned()));
                        continue;
                    }
                    let to_type = format!("({})", c::render(&self.strip(&ty), ""));
                    let cast = if self.moved(&own, &ty) {
                        to_type + "(void *)"
                    } else if (apart || self.record_typed.contains(code[from..to].trim()))
                        && self.points_to_value(&ty)
                        && !self.given_as_it_is(&own, &ty)
                        || !code[from..to].starts_with(&to_type)
                            && (others.iter()).any(|other| self.may_choose(&own, &ty, other))
                    {
                        to_type
                    } else {
                        continue;
                    };
                    convert(&code, (from, to), cast, &mut changes);
                }
            }
        }
        self.chosen(&code, &calls, &mut changes);
        self.compared(&code, &calls, &mut changes);
        self.converted(&code, &calls, &mut changes);
        let mut changes: Vec<((usize, usize), String)> = (changes.into_iter())
            .map(|(at, new)| ((at, at), new))
            .chain(gone.into_iter().map(|range| (range, String::new())))
            .chain(self.above_null(&code, &calls))
            .collect();
        if changes.is_empty() {
            return;
        }
        // The last first, so those before keep their places.
        changes.sort();
        changes.dedup();
        for (range, new) in changes.into_iter().rev() {
            shown.respell(line, edits, range, &new);
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
    }

    /// The calls of the line, and their arguments as what the callee takes.
    fn arguments_given(
        &self,
        line: &SourceLine,
        shown: &Shown,
        edits: &[LineEdit],
    ) -> (Vec<Call>, Vec<Given>) {
        let (mut calls, mut given) = (Vec::new(), Vec::new());
        for token in &line.tokens {
            let Some(callee) = called(token) else {
                continue;
            };
            let Some(signature) = self.callee_signature(callee) else {
                continue;
            };
            let after = token.start as usize + usize::from(token.len);
            let (Some(at), Some(open)) = (
                shown.name(token.start as usize, line, edits),
                shown.place(after, line),
            ) else {
                continue;
            };
            let at = at + converted(shown.text.get(at..open).unwrap_or(""));
            calls.push(Call {
                from: super::call_start(&shown.text, at),
                open,
                ret: signature.ret.clone(),
            });
            let Some(spans) = call_arguments(&line.text, after) else {
                continue;
            };
            let namesakes = self.namesakes(callee, signature.params.len());
            for (index, (_, ty)) in signature.params.iter().enumerate() {
                if let Some(&(from, to)) = self
                    .printed_position(&signature, index)
                    .and_then(|position| spans.get(position))
                    && let Some(from) = shown.place(from, line)
                    && let Some(to) = shown.place(to, line)
                    && from < to
                {
                    let others = namesakes.iter().map(|other| other.params[index].1.clone());
                    given.push((from, to, ty.clone(), others.collect()));
                }
            }
        }
        (calls, given)
    }

    /// The other functions of the callee's name that take `count` parameters.
    /// One without code of its own (inlined everywhere, or only declared) is
    /// not known here.
    fn namesakes(&self, callee: u64, count: usize) -> Vec<Signature> {
        let callee = self.bound_callees.get(&callee).copied().unwrap_or(callee);
        (globals::namesakes(self.set, callee).into_iter())
            .filter_map(|other| self.callee_signature(other))
            .filter(|other| other.params.len() == count)
            .collect()
    }

    /// Whether C++ may give a pointer `own` to a function that takes `other`
    /// and not to one that takes `ty`, by this argument: it takes `own` too,
    /// and `ty` is not nearer to it.
    fn may_choose(&self, own: &Ty, ty: &Ty, other: &Ty) -> bool {
        let Ty::Pointer { to: from, .. } = self.decayed(own) else {
            return false;
        };
        let own = self.pointer_to(*from.clone());
        // What it converts to, how, and how many of `const` and `volatile`
        // that adds.
        let taken = |ty: &Ty| {
            let Ty::Pointer {
                to,
                reference: false,
                ..
            } = self.decayed(ty)
            else {
                return None;
            };
            let has = self.qualifiers(&from).unwrap_or_default();
            let gets = self.qualifiers(&to).unwrap_or_default();
            if has.0 && !gets.0 || has.1 && !gets.1 {
                return None;
            }
            let added = usize::from(has.0 != gets.0) + usize::from(has.1 != gets.1);
            let pointee = self.canonical(&to, 0);
            let to = self.pointer_to(*to);
            let how = if pointee == self.canonical(&from, 0) {
                Taken::Same
            } else if pointee == Ty::Void {
                Taken::Void
            } else if matches!(self.base(&own, &to), Base::Begins | Base::Behind) {
                Taken::Base
            } else {
                return None;
            };
            Some((how, pointee, added, to))
        };
        let Some((how, other, added, other_pointer)) = taken(other) else {
            return false;
        };
        let Some((how_ty, ty, added_ty, pointer)) = taken(ty) else {
            return true;
        };
        if other == ty {
            return added < added_ty;
        }
        match (how_ty, how) {
            (Taken::Same, _) | (Taken::Base, Taken::Void) => false,
            (Taken::Base, Taken::Base) => !matches!(
                self.base(&pointer, &other_pointer),
                Base::Begins | Base::Behind
            ),
            _ => true,
        }
    }

    /// The pointer an array is given as, or the type itself.
    fn decayed(&self, ty: &Ty) -> Ty {
        match self.strip(ty) {
            Ty::Array { of, .. } => self.pointer_to(*of),
            ty => ty,
        }
    }

    /// The type of the place `code[from..to]` that a statement stores to, by
    /// its name where it declares it.
    fn stored_as(&self, code: &str, from: usize, to: usize, calls: &[Call]) -> Option<Ty> {
        let left = code[from..to].trim();
        let name = name_start(left.as_bytes(), left.len());
        let before = left[..name].trim_end();
        let declared = name_start(before.as_bytes(), before.len()) < before.len()
            || before.ends_with('>') && !before.ends_with("->")
            || before.ends_with('*') && !unary_star(before);
        if declared {
            return self.place(&left[name..]);
        }
        self.value_type(code, from, to, calls, 0)
    }

    /// The type C++ gives the expression `code[from..to]`, where that is a
    /// pointer or a place one can be made of.
    fn value_type(
        &self,
        code: &str,
        from: usize,
        to: usize,
        calls: &[Call],
        depth: usize,
    ) -> Option<Ty> {
        if depth > 16 || from >= to {
            return None;
        }
        let (from, to) = bare(code, from, to);
        let text = &code[from..to];
        if text.is_empty() {
            return None;
        }
        // `rsp - 0x18` of a local that begins there is shown as `&d` later.
        if let Some(slot) = stack::stack_address(text).and_then(|at| self.slots.get(&at)) {
            return Some(match self.strip(&slot.ty) {
                array @ Ty::Array { .. } => array,
                _ => self.pointer_to(slot.ty.clone()),
            });
        }
        if let Some(first) = operand::operators(code, from, to).first() {
            // `p + 1` points to the same, and `a = b` is what `a` is.
            if !matches!(first.text, "+" | "-" | "=") {
                return None;
            }
            let ty = self.value_type(code, from, first.at, calls, depth + 1)?;
            let pointer = matches!(self.strip(&ty), Ty::Pointer { .. });
            return (first.text == "=" || pointer).then_some(ty);
        }
        if let Some(rest) = text.strip_prefix('&') {
            let to_it = self.value_type(code, to - rest.len(), to, calls, depth + 1)?;
            return Some(self.pointer_to(to_it));
        }
        if text.starts_with('*') {
            return match self.strip(&self.value_type(code, from + 1, to, calls, depth + 1)?) {
                Ty::Pointer { to, .. } => Some(*to),
                Ty::Array { of, .. } => Some(*of),
                _ => None,
            };
        }
        if text.starts_with('(') {
            let close = operand::enclosing(code, from + 1, from + 1).ok()??.1 + 1;
            let inside = &code[from + 1..close - 1];
            if let Some(ty) = self.class_pointer(inside) {
                return Some(ty);
            }
            // `((struct T *)p)->m`, no conversion to another type.
            if !code[close..to].starts_with(['-', '.', '[']) {
                return None;
            }
            let ty = self.value_type(code, from + 1, close - 1, calls, depth + 1)?;
            return self.place_from(ty, &code[close..to]);
        }
        if let Some(call) = calls.iter().find(|call| call.from == from) {
            let close = operand::enclosing(code, call.open + 1, call.open + 1)
                .ok()??
                .1
                + 1;
            let ty = self.referred_to(call.ret.clone()?);
            return (close <= to)
                .then(|| self.place_from(ty, &code[close..to]))
                .flatten();
        }
        let found = self.place(text).or_else(|| {
            let bytes = text.as_bytes();
            let end = (0..bytes.len())
                .find(|at| !in_name(bytes, *at) && bytes[*at] != b':')
                .unwrap_or(text.len());
            let named = self.labelled();
            let mut named = named.iter().filter(|(_, name)| *name == text[..end]);
            let (address, _) = named.next()?;
            if named.next().is_some() {
                return None;
            }
            self.place_from(self.globals.get(address)?.ty.clone(), &text[end..])
        });
        found.map(|ty| self.referred_to(ty))
    }

    /// The type of what a reference names, or the type itself.
    fn referred_to(&self, ty: Ty) -> Ty {
        match self.strip(&ty) {
            Ty::Pointer {
                to,
                reference: true,
                ..
            } => *to,
            _ => ty,
        }
    }

    fn pointer_to(&self, ty: Ty) -> Ty {
        Ty::Pointer {
            to: Box::new(ty),
            size: self.abi.pointer_size,
            reference: false,
        }
    }

    /// The pointer to a class that `spelled` names: `const struct Tag *`.
    fn class_pointer(&self, spelled: &str) -> Option<Ty> {
        let mut stars = 0;
        let mut name = spelled.trim();
        while let Some(rest) = name.strip_suffix('*') {
            stars += 1;
            name = rest.trim_end();
            name = name.strip_suffix("*const").map_or(name, |_| {
                name.strip_suffix("const").unwrap_or(name).trim_end()
            });
        }
        while let Some(rest) = ["const ", "volatile "]
            .iter()
            .find_map(|word| name.strip_prefix(word))
        {
            name = rest;
        }
        let name = name.strip_prefix("struct ")?;
        self.resolvers.lookup(DefKind::Struct, name)?;
        (stars > 0).then_some(())?;
        let mut ty = Ty::Named {
            kind: DefKind::Struct,
            name: name.to_owned(),
        };
        for _ in 0..stars {
            ty = self.pointer_to(ty);
        }
        Some(ty)
    }

    /// Whether `ty` is a pointer to a number, a pointer or a class.
    pub(super) fn points_to_value(&self, ty: &Ty) -> bool {
        let Ty::Pointer {
            to,
            reference: false,
            ..
        } = self.strip(ty)
        else {
            return false;
        };
        matches!(self.strip(&to), Ty::Base { .. } | Ty::Pointer { .. })
            || self.aggregate(&to).is_some()
    }

    /// Whether two of the arms of one conditional are pointers C++ has no
    /// common type for: neither is a `void *`, nor points to a base of what
    /// the other points to.
    fn no_common_type(&self, arms: &[Option<Ty>]) -> bool {
        let known: Vec<Ty> = (arms.iter().flatten())
            .map(|own| self.decayed(own))
            .filter(|own| self.points_to_value(own))
            .collect();
        let unlike = |one: &Ty, other: &Ty| {
            let (Ty::Pointer { to: first, .. }, Ty::Pointer { to: second, .. }) = (one, other)
            else {
                return false;
            };
            self.canonical(first, 0) != self.canonical(second, 0)
                && self.base(one, other) == Base::Not
                && self.base(other, one) == Base::Not
        };
        (known.iter().enumerate())
            .any(|(at, one)| known[at + 1..].iter().any(|other| unlike(one, other)))
    }

    /// `c ? d : t` of a class and its base gives the address of the base,
    /// and is an error of two classes that have nothing to do with each other.
    fn chosen(&self, code: &str, calls: &[Call], changes: &mut Vec<(usize, String)>) {
        for (at, _) in code.match_indices(" ? ") {
            let (from, to) = region(code, at + 1);
            let from = from + statement(&code[from..to]);
            // `f(?, a)`: nothing before it.
            let Some(before) = code.get(from..at) else {
                continue;
            };
            let from = before.rfind(" = ").map_or(from, |last| from + last + 3);
            let arms = arms(code, from, to);
            let owns: Vec<Option<Ty>> = (arms.iter())
                .map(|&(from, to)| self.value_type(code, from, to, calls, 0))
                .collect();
            let changed = |changes: &[(usize, String)], from: usize| {
                changes.iter().any(|(at, _)| *at == from)
            };
            for (&(from, to), own) in arms.iter().zip(&owns) {
                if let Some(own) = own
                    && !changed(changes, from)
                    && (owns.iter().flatten()).any(|other| self.steps(own, other))
                {
                    convert(code, (from, to), "(void *)".into(), changes);
                }
            }
            // The pointer beside an integer is its address.
            if (arms.iter()).any(|&(from, to)| self.integer_word(code, from, to, calls))
                && !arms.iter().any(|&(from, _)| changed(changes, from))
                && !used_as_typed(code, from, to)
            {
                let pointer =
                    |own: &Option<Ty>| (own.as_ref()).is_some_and(|own| self.points_to_value(own));
                for (&arm, _) in (arms.iter().zip(&owns)).filter(|(_, own)| pointer(own)) {
                    convert(code, arm, INTEGER_CAST.into(), changes);
                }
                continue;
            }
            // One `void *` makes the other one too.
            if arms.iter().any(|&(from, _)| changed(changes, from))
                || used_as_typed(code, from, to)
                || !self.no_common_type(&owns)
            {
                continue;
            }
            let last = owns.iter().rposition(Option::is_some).unwrap_or(0);
            for (&arm, _) in (arms.iter().zip(&owns).take(last)).filter(|(_, own)| own.is_some()) {
                convert(code, arm, "(void *)".into(), changes);
            }
        }
    }

    /// Whether `code[from..to]` is a number of 64 bits: a variable the text
    /// declares as one, or a sum that begins with a conversion to one or with
    /// a register of no known type: `rsp - 0x38`.
    fn integer_word(&self, code: &str, from: usize, to: usize, calls: &[Call]) -> bool {
        let (from, to) = bare(code, from, to);
        let text = &code[from..to];
        let name = &text[..name_end(text.as_bytes(), 0)];
        let register = matches!(
            name.strip_prefix('r').unwrap_or(""),
            "ax" | "bx" | "cx" | "dx" | "si" | "di" | "bp" | "sp"
        ) || matches!(
            name,
            "r8" | "r9" | "r10" | "r11" | "r12" | "r13" | "r14" | "r15"
        );
        if text.starts_with(INTEGER_CAST)
            || register
                && !self.decls.contains_key(name)
                && !(self.value_type(code, from, from + name.len(), calls, 0))
                    .is_some_and(|ty| matches!(self.strip(&ty), Ty::Pointer { .. }))
        {
            let all = operand::operators(code, from, to);
            let end = all.first().map_or(to, |first| first.at);
            return all
                .iter()
                .all(|operator| matches!(operator.text, "+" | "-"))
                && (!register || code[from..end].trim_end() == name);
        }
        if text.starts_with("*(uint64_t*)") {
            return operand::operators(code, from, to).is_empty();
        }
        if text.is_empty() || name != text {
            return false;
        }
        if let Some(own) = self.value_type(code, from, to, calls, 0) {
            // A parameter, by the name its type gives it.
            return matches!(self.strip(&own), Ty::Base { encoding, .. }
                    if !matches!(encoding, Encoding::Float | Encoding::Other))
                && self.size_of(&own) == Some(8);
        }
        let declared = self.decls.get(text).and_then(|decl| decl.declared.as_ref());
        matches!(declared, Some(fields::Declared::Integer(spelled)) if spelled == "uint64_t")
            && !self.retyped.contains_key(text)
            && !self.replaced.contains_key(text)
    }

    /// Whether the arm is an address converted to a number, and nothing
    /// more: `(uint64_t)&x`, `(uint64_t)""`, `(uint64_t)p` of a pointer.
    fn address_word(&self, code: &str, (from, to): (usize, usize), calls: &[Call]) -> bool {
        let Some(text) = code[from..to].strip_prefix(INTEGER_CAST) else {
            return false;
        };
        let inner = from + INTEGER_CAST.len();
        operand::operators(code, from, to).is_empty()
            && (text.starts_with('"')
                || text.starts_with('&')
                || self.integer_word(code, inner, to, calls)
                || matches!(
                    self.decls.get(text).and_then(|decl| decl.declared.as_ref()),
                    Some(fields::Declared::Pointer { .. } | fields::Declared::Struct(_))
                )
                || (self.value_type(code, inner, to, calls, 0))
                    .is_some_and(|ty| matches!(self.strip(&ty), Ty::Pointer { .. })))
    }

    /// `p > 0` of an address, which is no number to C++: `p != 0`, the same
    /// for a number without a sign.
    fn above_null(&self, code: &str, calls: &[Call]) -> Vec<((usize, usize), String)> {
        let mut out = Vec::new();
        for (at, _) in code.match_indices(" > 0") {
            let after = &code[at + 4..];
            if !(after.is_empty() || after.starts_with([')', ';', ',', ' '])) {
                continue;
            }
            let (from, to) = region(code, at + 1);
            let from = from + statement(&code[from..to]);
            let all = operand::operators(code, from, to);
            let Some(own) = all.iter().position(|operator| operator.at == at + 1) else {
                continue;
            };
            // `!=` binds looser than `>`: nothing beside it may bind as it
            // does or tighter.
            let equality = operand::EQUALITY;
            let beside = [own.checked_sub(1), Some(own + 1)];
            if (beside.iter().flatten().filter_map(|&index| all.get(index)))
                .any(|other| other.precedence() >= equality)
            {
                continue;
            }
            let start = own.checked_sub(1).map_or(from, |before| all[before].end());
            let text = code[start..at].trim();
            let signed = (self.decls.get(text)).is_some_and(|decl| {
                !matches!(&decl.declared, Some(fields::Declared::Integer(spelled)) if spelled == "uint64_t")
                    && !matches!(
                        decl.declared,
                        Some(fields::Declared::Pointer { .. } | fields::Declared::Struct(_))
                    )
            });
            let pointer = self
                .value_type(code, start, at, calls, 0)
                .is_some_and(|ty| {
                    matches!(
                        self.strip(&ty),
                        Ty::Pointer {
                            reference: false,
                            ..
                        }
                    )
                });
            // A parameter is declared by its register there, whichever it is.
            let signed = signed
                || !self.decls.contains_key(text)
                    && (self.stored_params.values()).any(|ty| ty.starts_with("int"));
            if pointer && !signed {
                out.push(((at + 1, at + 2), "!=".to_owned()));
            }
        }
        out
    }

    /// `d == t` of a class and its base compares the address of the base.
    fn compared(&self, code: &str, calls: &[Call], changes: &mut Vec<(usize, String)>) {
        for sign in [" == ", " != ", " < ", " > ", " <= ", " >= "] {
            for (at, _) in code.match_indices(sign) {
                let (from, to) = region(code, at + 1);
                let from = from + statement(&code[from..to]);
                let all = operand::operators(code, from, to);
                let Some(own) = all.iter().position(|operator| operator.at == at + 1) else {
                    continue;
                };
                let binds = all[own].precedence();
                let start = (all[..own].iter().rev())
                    .find(|other| other.precedence() <= binds)
                    .map_or(from, |other| other.end());
                let end = (all[own + 1..].iter())
                    .find(|other| other.precedence() <= binds)
                    .map_or(to, |other| other.at);
                let sides = [(start, at), (all[own].end(), end)].map(|(from, to)| {
                    let lead = code[from..to].len() - code[from..to].trim_start().len();
                    (from + lead, self.value_type(code, from, to, calls, 0))
                });
                let [(left, Some(one)), (right, Some(other))] = &sides else {
                    continue;
                };
                if self.steps(one, other) {
                    changes.push((*left, "(void *)".into()));
                } else if self.steps(other, one) {
                    changes.push((*right, "(void *)".into()));
                }
            }
        }
    }

    /// The conversions written: `(struct Tag *)d` adds the offset too, and
    /// `(struct Two *)t` takes it off.
    fn converted(&self, code: &str, calls: &[Call], changes: &mut Vec<(usize, String)>) {
        for (open, _) in code.match_indices('(') {
            let Ok(Some((_, close))) = operand::enclosing(code, open + 1, open + 1) else {
                continue;
            };
            let at = close + 1;
            let Some(ty) = (code[open + 1..close].ends_with('*'))
                .then(|| self.class_pointer(&code[open + 1..close]))
                .flatten()
            else {
                continue;
            };
            let Some(end) = unary_end(code, at) else {
                continue;
            };
            // Of `(struct Tag *)(c ? a : b)` each one.
            if arms(code, at, end).iter().any(|&(from, to)| {
                self.value_type(code, from, to, calls, 0)
                    .is_some_and(|own| self.moved(&own, &ty))
            }) {
                changes.push((at, "(void *)".into()));
            }
        }
    }

    /// Whether the class may have a virtual base, which no debug information
    /// read here lists: it is only declared, or MSVC left room for the
    /// pointer to the table of such bases before its members.
    fn may_have_a_virtual_base(&self, def: &TypeDef) -> bool {
        if def.declaration_only {
            return true;
        }
        if self.abi.name != "win64" {
            // DWARF lists the pointer to the table such a class has.
            return def
                .fields
                .iter()
                .any(|field| field.name.starts_with("_vptr"));
        }
        let (bases, own): (Vec<_>, Vec<_>) =
            (def.fields.iter()).partition(|field| super::bases::is_base(&field.name));
        let mut used = if def.virtual_table { 8 } else { 0 };
        for base in bases {
            used = used.max(base.offset + self.size_of(&base.ty).unwrap_or(0));
        }
        let first = own.iter().map(|field| field.offset).min();
        first
            .or(def.size)
            .is_some_and(|first| first >= used.next_multiple_of(8) + 8)
    }

    /// Whether another function of the callee's name takes `count` parameters.
    pub(super) fn has_namesakes(&self, callee: u64, count: usize) -> bool {
        !self.namesakes(callee, count).is_empty()
    }

    /// Whether a value of type `own` is given to a parameter of type `ty`
    /// without a conversion the text would have to spell: numbers for numbers, a
    /// pointer to the same or to a class that begins with the other. An
    /// enumeration, a `bool` and a reference are given to their like alone.
    pub(super) fn given_as_it_is(&self, own: &Ty, ty: &Ty) -> bool {
        use super::Encoding;
        let number = |ty: &Ty| {
            matches!(ty, Ty::Base { encoding, .. }
                if matches!(encoding, Encoding::Signed | Encoding::Unsigned
                    | Encoding::SignedChar | Encoding::UnsignedChar))
        };
        let (own, ty) = (self.strip(own), self.strip(ty));
        match (&own, &ty) {
            (
                Ty::Pointer {
                    to: from,
                    reference: false,
                    ..
                },
                Ty::Pointer {
                    to,
                    reference: false,
                    ..
                },
            ) => {
                matches!(self.strip(to), Ty::Void)
                    || self.canonical(from, 0) == self.canonical(to, 0)
                    || self.base(&own, &ty) == Base::Begins
            }
            (Ty::Pointer { .. }, _) | (_, Ty::Pointer { .. }) => false,
            _ => number(&own) && number(&ty) || own == ty,
        }
    }

    /// Whether C++ makes another address of a pointer `from` where it gives
    /// it to a pointer `to`: one to a base that does not begin the class, or that
    /// may be a virtual one, of which the types say nothing.
    fn steps(&self, from: &Ty, to: &Ty) -> bool {
        match self.base(from, to) {
            Base::Behind => true,
            // What begins another class has no base, virtual or not, of it.
            Base::Hidden => self.base(to, from) != Base::Begins,
            Base::Begins | Base::Not => false,
        }
    }

    /// Whether C++ makes another address of a pointer in either direction: a
    /// cast back to the class takes off the offset of the base.
    fn moved(&self, from: &Ty, to: &Ty) -> bool {
        self.steps(from, to) || self.base(to, from) == Base::Behind
    }

    /// What the class `to` points to is to the one `from` points to.
    fn base(&self, from: &Ty, to: &Ty) -> Base {
        let class = |ty: &Ty| match self.strip(ty) {
            Ty::Pointer {
                to,
                reference: false,
                ..
            } => self
                .aggregate(&to)
                .is_some()
                .then(|| self.canonical(&to, 0)),
            _ => None,
        };
        let (Some(from), Some(to)) = (class(from), class(to)) else {
            return Base::Not;
        };
        if from == to {
            return Base::Not;
        }
        let mut open = vec![(from, 0u64)];
        let mut seen = 0;
        let (mut found, mut hidden) = (false, false);
        while let Some((class, at)) = open.pop() {
            seen += 1;
            if seen > MAX_CLASSES {
                return Base::Behind;
            }
            let Some(def) = self.aggregate(&class) else {
                continue;
            };
            hidden |= self.may_have_a_virtual_base(&def);
            for field in &def.fields {
                if !super::bases::is_base(&field.name) {
                    continue;
                }
                let at = at + field.offset;
                let base = self.canonical(&field.ty, 0);
                if base != to {
                    open.push((base, at));
                } else if at != 0 {
                    return Base::Behind;
                } else {
                    found = true;
                }
            }
        }
        match (found, hidden) {
            (true, _) => Base::Begins,
            (_, true) => Base::Hidden,
            _ => Base::Not,
        }
    }
}

/// How much of `text` is a conversion an edit writes together with the name
/// behind it: `*(struct T *)&` of `*(struct T *)&find`.
fn converted(text: &str) -> usize {
    let mut at = 0;
    loop {
        let rest = &text[at..];
        if rest.starts_with(['*', '&']) {
            at += 1;
        } else if rest.starts_with('(')
            && let Ok(Some((_, close))) = operand::enclosing(text, at + 1, at + 1)
        {
            at = close + 1;
        } else {
            return at;
        }
    }
}

/// Notes the conversion `cast` of the value `from..to`.
fn convert(
    code: &str,
    (from, to): (usize, usize),
    cast: String,
    changes: &mut Vec<(usize, String)>,
) {
    if operand::operators(code, from, to).is_empty() {
        changes.push((from, cast));
    } else {
        changes.push((from, cast + "("));
        changes.push((to, ")".into()));
    }
}

/// Whether the arm is the null pointer.
fn is_zero(code: &str, (from, to): (usize, usize)) -> bool {
    let (from, to) = bare(code, from, to);
    &code[from..to] == "0"
}

/// Whether the group `(from..to)` is read through or added to, which a
/// `void *` is not: `(c ? p : q)->n`, `*(c ? p : q)`.
fn used_as_typed(code: &str, from: usize, to: usize) -> bool {
    let Some(before) = code[..from].trim_end().strip_suffix('(') else {
        return false;
    };
    let after = code[to..].trim_start().strip_prefix(')').unwrap_or("");
    before.ends_with('*') || after.trim_start().starts_with(['-', '[', '+'])
}

/// The expression around `at`: up to the bracket it is in, a `;`, a brace or
/// a comma. The braces of a letter of a name (`\u{e9}`) are none.
fn region(code: &str, at: usize) -> (usize, usize) {
    let bytes = code.as_bytes();
    let ends = |at: usize| match bytes[at] {
        b';' | b',' => true,
        b'{' | b'}' => !in_name(bytes, at),
        _ => false,
    };
    let (mut from, mut depth) = (at, 0usize);
    while from > 0 {
        match bytes[from - 1] {
            b')' | b']' => depth += 1,
            b'(' | b'[' if depth == 0 => break,
            b'(' | b'[' => depth -= 1,
            _ if depth == 0 && ends(from - 1) => break,
            _ => {}
        }
        from -= 1;
    }
    let (mut to, mut depth) = (at, 0usize);
    while to < bytes.len() {
        match bytes[to] {
            b'(' | b'[' => depth += 1,
            b')' | b']' if depth == 0 => break,
            b')' | b']' => depth -= 1,
            _ if depth == 0 && ends(to) => break,
            _ => {}
        }
        to += 1;
    }
    (from, to)
}

/// Where the expression of `code` begins behind `if (..)`, `else` and
/// `return`.
fn statement(code: &str) -> usize {
    let mut at = 0;
    loop {
        at += code[at..].len() - code[at..].trim_start().len();
        let rest = &code[at..];
        if let Some(word) = ["else ", "return ", "do "]
            .iter()
            .find(|word| rest.starts_with(**word))
        {
            at += word.len();
        } else if let Some(word) = ["if (", "while (", "for (", "switch ("]
            .iter()
            .find(|word| rest.starts_with(**word))
            && let Ok(Some((_, close))) = operand::enclosing(code, at + word.len(), at + word.len())
        {
            at = close + 1;
        } else {
            return at;
        }
    }
}

/// `from..to` without spaces and parentheses around the whole.
fn bare(code: &str, mut from: usize, mut to: usize) -> (usize, usize) {
    loop {
        let text = &code[from..to];
        // Nothing but the spaces a comment leaves is nothing.
        to = from + text.trim_end().len();
        from = to.min(from + text.len() - text.trim_start().len());
        if from >= to || !code[from..to].starts_with('(') {
            return (from, to);
        }
        match operand::enclosing(code, from + 1, from + 1) {
            Ok(Some((_, close))) if close + 1 == to => (from, to) = (from + 1, close),
            _ => return (from, to),
        }
    }
}

/// The values `code[from..to]` may give: itself, or the two of `c ? a : b`.
fn arms(code: &str, from: usize, to: usize) -> Vec<(usize, usize)> {
    let (inner, end) = bare(code, from, to);
    let all = operand::operators(code, inner, end);
    if !all.iter().any(|operator| operator.text == "?") {
        let end = from + code[from..to].trim_end().len();
        let text = &code[from..end];
        return vec![(end - text.trim_start().len(), end)];
    }
    let mut out = Vec::new();
    let mut at = inner;
    for operator in &all {
        match operator.text {
            "?" => at = operator.end(),
            ":" => {
                out.extend(arms(code, at, operator.at));
                at = operator.end();
            }
            _ => {}
        }
    }
    out.extend(arms(code, at, end));
    out
}

/// Where the operand of a conversion that begins at `at` ends.
fn unary_end(code: &str, mut at: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let close = |at: usize| Some(operand::enclosing(code, at + 1, at + 1).ok()??.1 + 1);
    while matches!(bytes.get(at), Some(b'&' | b'*')) {
        at += 1;
    }
    if *bytes.get(at)? == b'(' {
        let end = close(at)?;
        // Another conversion, or a group.
        let next = bytes.get(end).copied().unwrap_or(b';');
        if in_name(bytes, end) || matches!(next, b'(' | b'&' | b'*') {
            return unary_end(code, end);
        }
        at = end;
    } else if in_name(bytes, at) {
        while at < bytes.len()
            && (in_name(bytes, at) || code[at..].starts_with("::") || bytes[at - 1] == b':')
        {
            at += if bytes[at] == b':' { 2 } else { 1 };
        }
    } else {
        return None;
    }
    loop {
        match bytes.get(at) {
            Some(b'(' | b'[') => at = close(at)?,
            Some(b'.') => at += 1,
            Some(b'-') if bytes.get(at + 1) == Some(&b'>') => at += 2,
            Some(_) if in_name(bytes, at) => at = name_end(bytes, at),
            _ => return Some(at),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_values_of_a_text_are_found() {
        let shown = |code: &str| -> Vec<String> {
            let all = arms(code, 0, code.len());
            all.iter()
                .map(|(from, to)| code[*from..*to].to_owned())
                .collect()
        };
        assert_eq!(shown(" d "), ["d"]);
        assert_eq!(shown("(c ? d : t)"), ["d", "t"]);
        assert_eq!(shown("a ? d : b ? (t) : 0"), ["d", "(t)", "0"]);
        assert_eq!(shown("f(a ? b : c)"), ["f(a ? b : c)"]);
        // What a comment leaves of an argument.
        assert_eq!(shown("   "), [""]);
        assert_eq!(bare("a(   )", 2, 5), (2, 2));
        assert_eq!(bare("( (d) )", 0, 7), (3, 4));
    }

    #[test]
    fn the_operand_of_a_conversion_ends_before_the_next_operator() {
        for (code, operand) in [
            ("d->two.x[i + 1] + 1", "d->two.x[i + 1]"),
            ("&n::f(a, b)->c)", "&n::f(a, b)->c"),
            ("(uint64_t)d, 1", "(uint64_t)d"),
            ("((struct T *)d)->m == 2", "((struct T *)d)->m"),
            ("d", "d"),
            ("(d)", "(d)"),
            (
                r"&n\u{e9}::f\u{e9}(a)->m\u{ef}n + 1",
                r"&n\u{e9}::f\u{e9}(a)->m\u{ef}n",
            ),
        ] {
            let end = unary_end(code, 0);
            assert_eq!(end.map(|end| &code[..end]), Some(operand), "{code}");
        }
        assert_eq!(unary_end(") + 1", 0), None);
    }

    /// `(void *)d + 1` is one byte on, not one element.
    #[test]
    fn a_converted_sum_has_parentheses() {
        for (arm, expected) in [("d", "(void *)d"), ("d + 1", "(void *)(d + 1)")] {
            let mut changes = Vec::new();
            convert(arm, (0, arm.len()), "(void *)".into(), &mut changes);
            let mut text = arm.to_owned();
            for (at, new) in changes.into_iter().rev() {
                text.insert_str(at, &new);
            }
            assert_eq!(text, expected);
        }
    }

    /// What is read through is no `void *`.
    #[test]
    fn a_choice_read_through_keeps_its_type() {
        for (code, typed) in [
            ("(c ? p : q)->n", true),
            ("*(c ? p : q)", true),
            ("(c ? p : q)[1]", true),
            ("*(uint64_t*)(c ? p : q)", false),
            ("f(c ? p : q)", false),
        ] {
            let from = code.find("c ?").unwrap();
            let to = code.find(" q").unwrap() + 2;
            assert_eq!(used_as_typed(code, from, to), typed, "{code}");
        }
    }

    #[test]
    fn a_name_stands_behind_the_conversion_written_with_it() {
        for (text, name) in [
            ("find", "find"),
            ("*(const struct T *)&find", "find"),
            ("(struct T *)n::find<int (*)(int)>", "n::find<int (*)(int)>"),
            ("(struct T *", "(struct T *"),
        ] {
            assert_eq!(&text[converted(text)..], name);
        }
    }

    #[test]
    fn a_place_stands_behind_the_condition_of_its_statement() {
        for (code, rest) in [
            ("    if (a == b) h->t = d", "h->t = d"),
            ("else return d", "d"),
            ("if (a) ? b", "? b"),
            ("format = d", "format = d"),
        ] {
            assert_eq!(&code[statement(code)..], rest);
        }
        let code = "f(a[1, 2] = b, c); g()";
        assert_eq!(region(code, 10), (2, 13));
        let code = r"{ cach\u{e9}(h)->t = \u{e9}t; }";
        assert_eq!(region(code, 19), (1, 28));
        assert_eq!(&code[1..28], r" cach\u{e9}(h)->t = \u{e9}t");
    }
}
