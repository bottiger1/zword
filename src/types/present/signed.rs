//! The integers of the readable view in the types they are declared with
//! ([`signs`](crate::types::signs)): what the set says of the members,
//! globals and calls of the text shown, and the changes written back as
//! edits of the stored lines.

use std::cell::RefCell;

use super::overloads::{Number, Own};
use super::{
    references::{Shown, shown},
    *,
};
use crate::decompile::guesses::{byte_merge, commentable};
use crate::types::signs::{self, Conversion, Int, Type};

/// Longer functions keep their conversions.
const MAX_LINES: usize = 20_000;
/// Lines of more words are replaced from their first change to their last.
const MAX_WORDS: usize = 400;

/// What the types say of the names of the text shown.
struct Said<'c, 'a> {
    context: &'c Context<'a>,
    /// The parameters the header declares, and the globals.
    roots: HashMap<String, Ty>,
    /// The functions by the name the text calls them; None for one of two.
    callees: HashMap<String, Option<u64>>,
    /// The calls of the lines by the end of the callee's name.
    calls: HashMap<(usize, usize), Signature>,
    /// The other functions of the callee's name, where there are any
    /// ([`Context::overloads`]).
    others: HashMap<(usize, usize), Option<Vec<Signature>>>,
    /// The calls whose text has the arguments the prototype declares, and in
    /// its order.
    declared: HashSet<(usize, usize)>,
    /// What the virtual functions called so far take, by the callee's text
    /// ([`Said::virtual_parameters`]).
    tables: RefCell<HashMap<String, Option<Vec<Type>>>>,
    /// The calls whose arguments were converted where that decides which
    /// function of a name C++ takes, or need not be.
    decided: RefCell<HashSet<(usize, usize)>>,
}

impl signs::Places for Said<'_, '_> {
    fn place(&self, text: &str) -> Option<Type> {
        let ty = self.typed(text)?;
        let ty = self.context.place(text).unwrap_or(ty);
        Some(match text.ends_with(')') {
            true => self.context.said_of_result(&ty),
            false => self.context.said(&ty),
        })
    }

    fn overloaded(&self, text: &str) -> bool {
        let table = format!("{}->", virtuals::TABLE);
        let found = text.rsplit_once(table.as_str()).and_then(|(path, call)| {
            let open = call.find('(')?;
            let (_, close) = operand::enclosing(&call[open..], 1, 1).ok()??;
            (open + close + 1 == call.len()).then(|| {
                Some(
                    self.context
                        .virtual_results(&self.class(path)?, &call[..open]),
                )
            })?
        });
        let long = Type::Int(Int {
            bits: 64,
            signed: true,
        });
        found.is_some_and(|results| {
            (results.iter()).any(|result| self.context.said_of_result(result) == long)
        })
    }

    fn argument(
        &self,
        callee: &str,
        line: usize,
        at: usize,
        index: usize,
        count: usize,
    ) -> Option<Type> {
        let Some(signature) = self.calls.get(&(line, at)) else {
            let mut tables = self.tables.borrow_mut();
            let taken = tables
                .entry(callee.to_owned())
                .or_insert_with(|| self.virtual_parameters(callee))
                .as_ref()?;
            return (taken.len() == count).then(|| taken[index]);
        };
        let position = |index| match self.declared.contains(&(line, at)) {
            true => self.context.declared_place(signature, index),
            false => self.context.printed_position(signature, index),
        };
        let last = signature.params.len().checked_sub(1)?;
        // Not where more or fewer are printed than the prototype has.
        if (0..=last).any(|index| position(index).is_none())
            || (0..=last).filter_map(position).max()? + 1 != count
        {
            return None;
        }
        let index = (0..=last).find(|&parameter| position(parameter) == Some(index))?;
        Some(self.context.said(&signature.params[index].1))
    }

    fn chosen(
        &self,
        line: usize,
        at: usize,
        arguments: &[(usize, &str, Type)],
    ) -> Vec<(usize, Conversion)> {
        let (Some(others), Some(signature)) =
            (self.others.get(&(line, at)), self.calls.get(&(line, at)))
        else {
            return Vec::new();
        };
        // C++ reads the text: its arguments must be the declared ones.
        if !self.declared.contains(&(line, at)) {
            return Vec::new();
        }
        let Some(others) = others else {
            return Vec::new();
        };
        let places: Option<Vec<usize>> = (0..signature.params.len())
            .map(|parameter| self.context.declared_place(signature, parameter))
            .collect();
        let given = |(parameter, place): (usize, &usize)| {
            let (_, text, ty) = arguments.iter().find(|(index, ..)| index == place)?;
            // The readable view shows the byte alone.
            let own = match byte_merge(text) {
                Some((upper, low))
                    if commentable(upper)
                        && self.context.size_of(&signature.params[parameter].1) == Some(1) =>
                {
                    self.byte(low)
                }
                _ if self
                    .context
                    .refers_to_object(&signature.params[parameter].1) =>
                {
                    match self.object(text) {
                        Some(object) => Own::Object(object),
                        None => self.own(text, *ty),
                    }
                }
                _ => self.own(text, *ty),
            };
            Some((*text, own))
        };
        let Some(places) = places else {
            return Vec::new();
        };
        let Some(given) = places
            .iter()
            .enumerate()
            .map(given)
            .collect::<Option<Vec<_>>>()
        else {
            return Vec::new();
        };
        let Some(chosen) = (self.context).conversions_to_choose(signature, others, &given) else {
            return Vec::new();
        };
        self.decided.borrow_mut().insert((line, at));
        (places.into_iter().zip(chosen))
            .filter_map(|(place, conversion)| Some((place, conversion?)))
            .collect()
    }
}

impl Said<'_, '_> {
    /// The type of the object `text` is: `*o`, `*(const struct item *)v1`,
    /// `p->at`, `value` of a `const struct rec &value`. None for a pointer
    /// or a number, and where the types do not say.
    fn object(&self, text: &str) -> Option<Ty> {
        let text = text.trim();
        let single = |text: &str| {
            operand::code(text)
                .is_some_and(|code| operand::operators(&code, 0, code.len()).is_empty())
        };
        if !single(text) {
            return None;
        }
        if let Some(pointer) = text.strip_prefix('*') {
            let ty = match self.context.converted_to(pointer) {
                Some(ty) => ty,
                None => self.typed(pointer)?,
            };
            return match self.context.decayed(&ty) {
                Ty::Pointer {
                    to,
                    reference: false,
                    ..
                } => self.context.aggregate(&to).map(|_| *to),
                _ => None,
            };
        }
        let ty = object(self.typed(text)?);
        self.context.aggregate(&ty).map(|_| ty)
    }

    /// What `text`, the low byte of an argument, is.
    fn byte(&self, text: &str) -> Own {
        if let Some(ty) = self.typed(text) {
            return (self.context).own_number(text, self.context.said(&ty), Some(&ty));
        }
        let code = operand::code(text).unwrap_or_default();
        if operand::number(code.trim()).is_some() {
            return Own::Number(Number::Int(true));
        }
        match text.starts_with("*(uint8_t*)") && operand::operators(&code, 0, code.len()).is_empty()
        {
            true => Own::Number(Number::Char(Some(false))),
            false => (self.context).own_number(text, Type::Other, None),
        }
    }

    /// What the argument `text` is, read as `ty`. A sum or product of
    /// numbers is a `double` with one in it, else a `float` with one in it.
    fn own(&self, text: &str, ty: Type) -> Own {
        let code = operand::code(text);
        // `&p->names`, an array: no pointer to its first element.
        let place = (code.as_deref().map(str::trim)).and_then(|code| code.strip_prefix('&'));
        let typed = self.typed(text).or_else(|| {
            let place = place.filter(|_| matches!(ty, Type::Pointer(_)))?;
            Some(self.context.pointer_to(self.typed(place)?))
        });
        if typed.is_none()
            && let Some(place) = place
            && operand::operators(place, 0, place.len()).is_empty()
        {
            return Own::Pointer(None);
        }
        let own = (self.context).own_number(text, ty, typed.as_ref());
        let (Own::Unknown, Some(code)) = (&own, code) else {
            return own;
        };
        let operators = operand::operators(&code, 0, code.len());
        if operators.is_empty()
            || !(operators.iter()).all(|operator| matches!(operator.text, "+" | "-" | "*" | "/"))
        {
            return own;
        }
        let mut from = 0;
        let mut found = None;
        for to in (operators.iter())
            .map(|operator| operator.at)
            .chain([code.len()])
        {
            let part = code[from..to].trim();
            from = (to + 1).min(code.len());
            let number = match self.typed(part) {
                Some(ty) => self
                    .context
                    .own_number(part, self.context.said(&ty), Some(&ty)),
                None if part.contains('.')
                    && part.starts_with(|first: char| first.is_ascii_digit()) =>
                {
                    self.context.own_number(part, Type::Float, None)
                }
                None => Own::Unknown,
            };
            match number {
                Own::Number(Number::Double) => found = Some(Number::Double),
                Own::Number(Number::Float) => {
                    found.get_or_insert(Number::Float);
                }
                Own::Number(Number::Int(_) | Number::Short(_) | Number::Char(_) | Number::Bool) => {
                }
                _ => return own,
            }
        }
        found.map_or(own, Own::Number)
    }

    /// What `p->__vftable->name` takes, by the place each argument has in
    /// the text, where every function of the name in the table takes the
    /// same.
    fn virtual_parameters(&self, callee: &str) -> Option<Vec<Type>> {
        let table = format!("{}->", virtuals::TABLE);
        let (path, name) = callee.rsplit_once(table.as_str())?;
        let functions = self.context.virtuals_named(&self.class(path)?, name);
        let mut taken = functions.iter().map(|signature| {
            let known = !signature.variadic && self.context.hidden_return(signature) == Ok(None);
            let types = signature.params.iter().enumerate().map(|(index, (_, ty))| {
                (self.context.printed_position(signature, index) == Some(index))
                    .then(|| self.context.said(ty))
            });
            known.then(|| types.collect::<Option<Vec<Type>>>())?
        });
        let first = taken.next()??;
        taken
            .all(|other| other.as_ref() == Some(&first))
            .then_some(first)
    }

    /// The type of `p->a[i].b`, `g.a`, `f(x)->a`, `((struct s *)v1)->a`,
    /// `p->hook(x)`, `(*hook)(x)` and `p->__vftable->name(p, x)`.
    fn typed(&self, text: &str) -> Option<Ty> {
        if let Some(ty) = self.context.place(text) {
            return Some(ty);
        }
        if text.starts_with('(') {
            let close = operand::enclosing(text, 1, 1).ok()??.1;
            let inner = text[1..close].trim();
            if let Some(pointer) = inner.strip_prefix('*') {
                if !operand::operators(inner, 0, inner.len()).is_empty() {
                    return None;
                }
                // Calling a function and calling what points to it is one.
                let ty = self.typed(pointer.trim())?;
                let rest = &text[close + 1..];
                return rest.starts_with('(').then(|| self.reached(ty, rest))?;
            }
            let (open, to) = operand::enclosing(inner, 1, 1).ok()??;
            if open != 0 || !operand::operators(inner, 0, inner.len()).is_empty() {
                return None;
            }
            let ty =
                c::parse_type(&inner[1..to], &self.context.abi, &self.context.resolvers).ok()?;
            return self.reached(ty, &text[close + 1..]);
        }
        let end = text
            .find(['(', '[', '.'])
            .into_iter()
            .chain(text.find("->"))
            .min()
            .unwrap_or(text.len());
        let (name, rest) = text.split_at(end);
        if rest.starts_with('(') && !self.callees.contains_key(name) {
            // `hook(x)`: a variable, a parameter or a global.
            let ty = self
                .context
                .place(name)
                .or_else(|| self.roots.get(name).cloned())?;
            return self.reached(ty, rest);
        }
        if rest.starts_with('(') {
            let close = operand::enclosing(rest, 1, 1).ok()??.1;
            let after = &rest[close + 1..];
            let callee = (*self.callees.get(name)?)?;
            // One of the functions merged there returns something else.
            if self.context.result_differs(callee) {
                return None;
            }
            let ty = object(self.context.callee_signature(callee)?.ret?);
            return self.reached(ty, after);
        }
        let place = self.context.place(name);
        let ty = match place.as_ref().or_else(|| self.roots.get(name))? {
            // `value.count` of a `const struct rec &value`.
            Ty::Pointer {
                to,
                reference: true,
                ..
            } if rest.starts_with('.') => (**to).clone(),
            ty => ty.clone(),
        };
        self.reached(ty, rest)
    }

    /// The type of what `rest` names of an object of type `ty`, as
    /// `Context::place_from`, and through calls of pointers to functions and
    /// of the virtual functions the class declares.
    fn reached(&self, ty: Ty, rest: &str) -> Option<Ty> {
        let Some(open) = Self::first_call(rest) else {
            return self.context.place_from(ty, rest);
        };
        let close = operand::enclosing(&rest[open..], 1, 1).ok()??.1;
        let callee = &rest[..open];
        let table = format!("{}->", virtuals::TABLE);
        let result = if let Some((path, name)) = callee.rsplit_once(table.as_str()) {
            let class = self.class_of(path, |path| self.context.place_from(ty.clone(), path))?;
            let mut results = self.context.virtual_results(&class, name).into_iter();
            let result = results.next()?;
            // Overloads of one name need not return one type.
            results.all(|other| other == result).then_some(result)?
        } else {
            let pointer = self.context.place_from(ty, callee)?;
            let function = match self.context.strip(&pointer) {
                Ty::Pointer { to, .. } => self.context.strip(&to),
                ty => ty,
            };
            let Ty::Function(signature) = function else {
                return None;
            };
            signature.ret?
        };
        self.reached(object(result), &rest[open + close + 1..])
    }

    /// The class of the object `path` of `path->__vftable` or
    /// `path.__vftable` leads to.
    fn class(&self, path: &str) -> Option<Ty> {
        self.class_of(path, |path| self.typed(path))
    }

    fn class_of(&self, path: &str, typed: impl Fn(&str) -> Option<Ty>) -> Option<Ty> {
        let Some(pointer) = path.strip_suffix("->") else {
            return typed(path.strip_suffix('.')?);
        };
        match self.context.strip(&typed(pointer)?) {
            Ty::Pointer { to, .. } => Some(*to),
            _ => None,
        }
    }

    /// Where the first `(` of `rest` is that stands in no subscript.
    fn first_call(rest: &str) -> Option<usize> {
        let mut depth = 0usize;
        rest.bytes().position(|byte| {
            match byte {
                b'[' => depth += 1,
                b']' => depth = depth.saturating_sub(1),
                _ => {}
            }
            byte == b'(' && depth == 0
        })
    }
}

/// What a value of the type `ty` names: the object a reference is of.
fn object(ty: Ty) -> Ty {
    match ty {
        Ty::Pointer {
            to,
            reference: true,
            ..
        } => *to,
        ty => ty,
    }
}

impl Context<'_> {
    /// What a call that returns `ty` is: all of the register, whatever the
    /// constants of an enumeration are called.
    fn said_of_result(&self, ty: &Ty) -> Type {
        match (self.said(ty), self.wide_enum(ty)) {
            (Type::Other, Some(signed)) => Type::Int(Int { bits: 64, signed }),
            (said, _) => said,
        }
    }

    /// Whether an enumeration of 64 bits is one of signed numbers; None for
    /// another type.
    fn wide_enum(&self, ty: &Ty) -> Option<bool> {
        let Ty::Named {
            kind: DefKind::Enum,
            name,
        } = self.strip(ty)
        else {
            return None;
        };
        let of = self.resolvers.lookup(DefKind::Enum, &name)?.target?;
        match self.said(&of) {
            Type::Int(Int { bits: 64, signed }) => Some(signed),
            _ => None,
        }
    }

    pub(super) fn said(&self, ty: &Ty) -> Type {
        match self.strip(ty) {
            Ty::Base { encoding, size, .. } => {
                let signed = match encoding {
                    Encoding::Signed | Encoding::SignedChar => true,
                    Encoding::Unsigned | Encoding::UnsignedChar => false,
                    Encoding::Float => return Type::Float,
                    Encoding::Bool | Encoding::Other => return Type::Other,
                };
                match size {
                    1 | 2 | 4 | 8 => Type::Int(Int {
                        bits: size * 8,
                        signed,
                    }),
                    _ => Type::Other,
                }
            }
            Ty::Pointer {
                to: element,
                reference: false,
                ..
            }
            | Ty::Array { of: element, .. } => match self.said_element(&element) {
                Some(int) => Type::Pointer(Some(int)),
                None => Type::Pointer(None),
            },
            _ => Type::Other,
        }
    }

    /// Whether [`signs`] reads what `ty` points to as the number it is. Of
    /// a typedef, an enumeration or a `bool` it knows only that it is none
    /// it reads, and `*p * k` of an `int k` says nothing of wrapping then.
    pub(super) fn points_to_plain_number(&self, ty: &Ty) -> bool {
        let Ty::Pointer {
            to,
            reference: false,
            ..
        } = ty
        else {
            return false;
        };
        let element = match &**to {
            Ty::Qualified {
                is_volatile: false,
                ty,
                ..
            } => ty,
            _ => to,
        };
        let Ty::Base { name, .. } = &**element else {
            return false;
        };
        match self.said(element) {
            Type::Int(int) => signs::int(name) == Some(int),
            Type::Float => true,
            _ => false,
        }
    }

    /// The integer type `spelling` names, its words in any order.
    fn integer(&self, spelling: &str) -> Option<Int> {
        signs::int(spelling).or_else(|| {
            let ty = c::parse_type(spelling, &self.abi, &self.resolvers).ok()?;
            match self.said(&ty) {
                Type::Int(int) => Some(int),
                _ => None,
            }
        })
    }

    fn said_element(&self, element: &Ty) -> Option<Int> {
        match self.strip(element) {
            element @ Ty::Base { .. } => match self.said(&element) {
                Type::Int(int) => Some(int),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether [`settle_signs`](Self::settle_signs) writes this function's
    /// lines once the types are in them.
    pub(super) fn settles_signs(&self) -> bool {
        self.neighbours
            .is_some_and(|neighbours| neighbours.readable())
            && self.function.len() <= MAX_LINES
            && matches!(self.abi.name, "sysv-x86_64" | "win64")
    }

    /// Writes the lines of the whole function with the conversions its
    /// integers need, and gives what each line changed reads as. The header
    /// has the result of `signature` where `result_shown`. The stored texts
    /// of lines with a call of one of several functions of a name that no
    /// conversion could choose, and whose arguments are not listed as the
    /// registers are, come second.
    pub(super) fn settle_signs(
        &self,
        lines: &[SourceLine],
        edits: &mut [Vec<LineEdit>],
        signature: Option<&Signature>,
        result_shown: bool,
    ) -> (HashMap<String, String>, HashSet<String>) {
        let (mut out, mut undecided) = (HashMap::new(), HashSet::new());
        if lines.len() > MAX_LINES || !matches!(self.abi.name, "sysv-x86_64" | "win64") {
            return (out, undecided);
        }
        let Some(header) = lines.iter().position(|line| own_header(line, self.entry)) else {
            return (out, undecided);
        };
        let texts: Vec<Shown> = (lines.iter().zip(&*edits))
            .map(|(line, edits)| shown(line, edits))
            .collect();
        let head = texts[header].text.clone();
        let Some((ret, parameters)) = header_parts(&head) else {
            return (out, undecided);
        };
        // The type the header was written from, else what it says; not read,
        // the result keeps every conversion.
        let result = signature
            .filter(|_| result_shown)
            .map(|signature| signature.ret.clone());
        let returns_declared = result.is_some();
        let returns = match result {
            Some(result) => result.map(|ty| self.said(&ty)),
            None => ret.and_then(|ret| self.integer(&ret)).map(Type::Int),
        };
        let returns = returns
            .filter(|ty| matches!(ty, Type::Int(_)))
            .unwrap_or(Type::Other);
        let mut said = Said {
            context: self,
            roots: HashMap::new(),
            callees: HashMap::new(),
            calls: HashMap::new(),
            others: HashMap::new(),
            declared: HashSet::new(),
            tables: RefCell::default(),
            decided: RefCell::default(),
        };
        for (start, label) in self.labelled() {
            if let Some(global) = self.globals.get(&start) {
                said.roots.insert(label, global.ty.clone());
            }
        }
        let mut stated = HashMap::new();
        // Shown as the same number by another name: the declaration's wins.
        let mut same = HashSet::new();
        for (name, ty) in signature.iter().flat_map(|signature| &signature.params) {
            let name = crate::ident::display(name);
            let Some(parameter) = parameters.iter().find(|parameter| parameter.name == name) else {
                continue;
            };
            let Type::Int(int) = self.said(ty) else {
                said.roots.insert(name.into_owned(), ty.clone());
                continue;
            };
            match signs::int(&parameter.ty) {
                Some(shown) if shown != int => {
                    stated.insert(name.into_owned(), int);
                }
                Some(_) => {
                    same.insert(name.into_owned());
                }
                None => {}
            }
        }
        // Nothing but the code says that these are signed.
        let used = (parameters.iter())
            .filter(|parameter| parameter.ty == "int32_t")
            .filter(|parameter| {
                !(signature.iter())
                    .flat_map(|signature| &signature.params)
                    .any(|(name, ty)| {
                        crate::ident::display(name) == parameter.name
                            && matches!(self.said(ty), Type::Int(_))
                    })
            })
            .map(|parameter| parameter.name.clone())
            .collect();
        let declared = |index: usize, open: usize, signature: &Signature| {
            let text = &texts[index].text;
            call_arguments(text, open).is_some_and(|spans| {
                let arguments: Vec<&str> =
                    spans.iter().map(|&(from, to)| &text[from..to]).collect();
                self.as_declared(signature, &arguments)
            })
        };
        for (index, (from, open), callee) in called_names(lines, edits, &texts, header + 1) {
            said.callees
                .entry(texts[index].text[from..open].to_owned())
                .and_modify(|known| *known = known.filter(|known| *known == callee))
                .or_insert(Some(callee));
            if let Some(signature) = self.callee_signature(callee) {
                let at = (index - header - 1, open);
                let others = self.overloads(callee, &signature);
                if others.as_ref().is_none_or(|others| !others.is_empty()) {
                    said.others.insert(at, others);
                }
                if declared(index, open, &signature) {
                    said.declared.insert(at);
                }
                said.calls.insert(at, signature);
            }
        }
        // The virtual functions, by the entry of the table each call loads:
        // those of a name of several, and those listed as they are declared.
        let mut virtual_calls = HashSet::new();
        for (index, line) in lines.iter().enumerate().skip(header + 1) {
            let calls = self.overloaded_entries.get(&line.text);
            for (open, called) in calls.into_iter().flatten() {
                let Some(called) = called else {
                    continue;
                };
                let Some(end) = called.shown_at(&texts[index], *open, line, &edits[index]) else {
                    continue;
                };
                let at = (index - header - 1, end);
                let overloaded = called
                    .others
                    .as_ref()
                    .is_none_or(|others| !others.is_empty());
                if !declared(index, end, &called.signature)
                    || called.signature.variadic
                    || !overloaded && !self.lists_otherwise(&called.signature)
                {
                    continue;
                }
                said.declared.insert(at);
                if overloaded {
                    said.others.insert(at, called.others.clone());
                    virtual_calls.insert(at);
                }
                said.calls.insert(at, called.signature.clone());
            }
        }
        // Signed since the prototype says so; `long long int` and a typedef
        // are read as the integers they are, or their sums would wrap unseen.
        let signed: HashMap<&str, Int> = (parameters.iter())
            .filter(|_| texts[header].text != lines[header].text)
            .filter_map(|parameter| {
                // `Val<int &>::value` is read by no parser: the header was
                // written from the type itself.
                let shown = self.integer(&parameter.ty).or_else(|| {
                    let (_, ty) = (signature.iter())
                        .flat_map(|signature| &signature.params)
                        .find(|(name, _)| crate::ident::display(name) == parameter.name)?;
                    match self.said(ty) {
                        Type::Int(int) => Some(int),
                        _ => None,
                    }
                });
                Some((parameter.name.as_str(), shown?))
            })
            .filter(|(_, ty)| ty.signed)
            .collect();
        let text = signs::Text {
            lines: texts[header + 1..]
                .iter()
                .map(|shown| shown.text.as_str())
                .collect(),
            returns,
            returns_declared,
            parameters: parameters
                .iter()
                .map(|parameter| {
                    let ty = signed.get(parameter.name.as_str());
                    let ty = ty.map_or_else(|| parameter.ty.clone(), |ty| ty.spelled());
                    (parameter.name.clone(), ty)
                })
                .collect(),
            stated,
            used,
            wrapping: signed.keys().map(|&name| name.to_owned()).collect(),
        };
        let (written, restated) = loop {
            said.decided.borrow_mut().clear();
            let settled = signs::settle(&text, &said);
            let open: Vec<(usize, usize)> = (said.declared.iter())
                .filter(|at| said.others.contains_key(at) && !said.decided.borrow().contains(at))
                .copied()
                .collect();
            for at in &open {
                if self.lists_otherwise(&said.calls[at]) {
                    undecided.insert(lines[header + 1 + at.0].text.clone());
                }
            }
            // Such a call reads as if nothing were known of its order.
            let again = !open.is_empty();
            for at in open {
                said.others.remove(&at);
                said.declared.remove(&at);
                if virtual_calls.contains(&at) {
                    said.calls.remove(&at);
                }
            }
            if !again {
                break settled;
            }
        };
        for (index, new) in written {
            out.insert(text.lines[index].to_owned(), new);
        }
        if !restated.is_empty() || !same.is_empty() {
            let mut new = head.clone();
            for parameter in parameters.iter().rev() {
                if (restated.contains(&parameter.name) || same.contains(&parameter.name))
                    && let Some((_, ty)) = signature
                        .iter()
                        .flat_map(|signature| &signature.params)
                        .find(|(name, _)| crate::ident::display(name) == parameter.name)
                {
                    let declared = c::render(ty, &parameter.name);
                    new.replace_range(parameter.from..parameter.to, &declared);
                }
            }
            if new != head {
                out.insert(head, new);
            }
        }
        self.write_signs(&out, lines, edits);
        (out, undecided)
    }

    /// The functions the lines from `first` on call, by the names the text
    /// has for them; `None` for a name of two.
    pub(super) fn callees_shown(
        &self,
        lines: &[SourceLine],
        edits: &[Vec<LineEdit>],
        first: usize,
    ) -> HashMap<String, Option<u64>> {
        let texts: Vec<Shown> = (lines.iter().zip(edits))
            .map(|(line, edits)| shown(line, edits))
            .collect();
        let mut callees = HashMap::new();
        for (index, (from, open), callee) in called_names(lines, edits, &texts, first) {
            // `&names()`: the address belongs to no name.
            let name = texts[index].text[from..open].trim_start_matches('&');
            callees
                .entry(name.to_owned())
                .and_modify(|known: &mut Option<u64>| {
                    *known = known.filter(|known| *known == callee)
                })
                .or_insert(Some(callee));
        }
        // A call written anew with what stands around it, `&names()`.
        for (line, edits) in lines.iter().zip(edits).skip(first) {
            for token in &line.tokens {
                let from = token.start as usize;
                let to = from + usize::from(token.len);
                if let Some(callee) = called(token)
                    && let Some(name) = line.text.get(from..to)
                    && let Some(edit) =
                        (edits.iter()).find(|edit| edit.start <= from && to <= edit.end)
                    && edit.text.contains(&format!("{name}("))
                {
                    callees
                        .entry(name.to_owned())
                        .and_modify(|known: &mut Option<u64>| {
                            *known = known.filter(|known| *known == callee)
                        })
                        .or_insert(Some(callee));
                }
            }
        }
        callees
    }

    /// Makes the lines read as `signs` says ([`Self::settle_signs`]).
    pub(super) fn write_signs(
        &self,
        signs: &HashMap<String, String>,
        lines: &[SourceLine],
        edits: &mut [Vec<LineEdit>],
    ) {
        if signs.is_empty() {
            return;
        }
        for (line, edits) in lines.iter().zip(edits) {
            let now = shown(line, edits);
            if let Some(new) = signs.get(&now.text) {
                for (from, to, text) in changes(&now.text, new).into_iter().rev() {
                    now.respell(line, edits, (from, to), &text);
                }
                edits.sort_by_key(|edit| (edit.start, edit.end));
            }
        }
    }
}

/// Each call of a function known by its address in the lines from `first`
/// on: the line, where the name stands in its text, and the function.
fn called_names(
    lines: &[SourceLine],
    edits: &[Vec<LineEdit>],
    texts: &[Shown],
    first: usize,
) -> Vec<(usize, (usize, usize), u64)> {
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate().skip(first) {
        for token in &line.tokens {
            if let Some(callee) = called(token)
                && let Some(from) = texts[index].start(token.start as usize, line, &edits[index])
                && let Some(open) = texts[index].text[from..].find('(').map(|at| from + at)
            {
                found.push((index, (from, open), callee));
            }
        }
    }
    found
}

struct Parameter {
    /// Where the header declares it.
    from: usize,
    to: usize,
    ty: String,
    name: String,
}

/// The integer type of the result, where it is one ([`returned`]), and the
/// parameters `head` declares.
fn header_parts(head: &str) -> Option<(Option<String>, Vec<Parameter>)> {
    let code = operand::code(head)?;
    let end = code.trim_end().strip_suffix('{')?.trim_end();
    let close = end.strip_suffix(')')?.len();
    let mut depth = 0usize;
    let mut open = None;
    for (at, byte) in code[..=close].bytes().enumerate().rev() {
        match byte {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    open = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let open = open?;
    let mut parts = Vec::new();
    let mut from = open + 1;
    let mut depth = 0i32;
    for (at, byte) in code[open + 1..close].bytes().enumerate() {
        match byte {
            b'(' | b'<' | b'[' => depth += 1,
            b')' | b'>' | b']' => depth -= 1,
            b',' if depth == 0 => {
                parts.push((from, open + 1 + at));
                from = open + 2 + at;
            }
            _ => {}
        }
    }
    parts.push((from, close));
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let parameters = parts
        .into_iter()
        .filter_map(|(from, to)| {
            let part = &code[from..to];
            let from = to - part.trim_start().len();
            let to = from + part.trim().len();
            let part = &code[from..to];
            let ty = part.trim_end_matches(word);
            (ty.len() < part.len() && !ty.is_empty()).then(|| Parameter {
                from,
                to,
                ty: ty.trim().to_owned(),
                name: part[ty.len()..].to_owned(),
            })
        })
        .collect();
    Some((returned(&code[..open]).map(str::to_owned), parameters))
}

/// The words of an integer type in whatever order (`short unsigned int`,
/// `unsigned const long long`) that `lead`, a header up to its parameters,
/// says the function returns. None where that is no integer or `lead` is
/// not read: `short unsigned int *f` returns an address, whose upper half is
/// read too.
fn returned(lead: &str) -> Option<&str> {
    let lead = lead.trim();
    let mut end = 0;
    loop {
        let rest = lead[end..].trim_start();
        let from = lead.len() - rest.len();
        let length = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        let word = &rest[..length];
        let integer = signs::int(word).is_some()
            || matches!(word, "signed" | "unsigned" | "long" | "const" | "volatile");
        if !integer {
            break;
        }
        end = from + length;
    }
    // What stands behind them is the name, which may hold spaces and signs
    // in its arguments and as an operator (`list<int *, 3>::operator int`).
    let name = lead[end..].trim_start();
    let plain = name.split("operator").next().unwrap_or_default();
    let mut depth = 0i32;
    let named = plain.chars().all(|c| {
        depth += i32::from(c == '<') - i32::from(c == '>');
        depth > 0 || !matches!(c, '*' | '&' | '(' | ')')
    });
    let typed = ["float", "double", "struct", "union", "enum", "class"]
        .iter()
        .any(|word| name.split(' ').next() == Some(word));
    (end > 0 && !name.is_empty() && named && !typed).then_some(&lead[..end])
}

/// The words, numbers and signs of `text`.
fn parts(text: &str) -> Vec<&str> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let length = match word(first) {
            true => rest.find(|c| !word(c)).unwrap_or(rest.len()),
            false => first.len_utf8(),
        };
        let (part, after) = rest.split_at(length);
        out.push(part);
        rest = after;
    }
    out
}

/// What is to replace in `was` to have `new`.
pub(super) fn changes(was: &str, new: &str) -> Vec<(usize, usize, String)> {
    let (one, two) = (parts(was), parts(new));
    let head = one.iter().zip(&two).take_while(|(a, b)| a == b).count();
    let tail = (one[head..].iter().rev())
        .zip(two[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut at: usize = one[..head].iter().map(|part| part.len()).sum();
    let (one, two) = (&one[head..one.len() - tail], &two[head..two.len() - tail]);
    if one.len() > MAX_WORDS || two.len() > MAX_WORDS {
        let length: usize = one.iter().map(|part| part.len()).sum();
        return vec![(at, at + length, two.concat())];
    }
    // The longest common sequence of what follows each pair of places.
    let mut common = vec![vec![0u16; two.len() + 1]; one.len() + 1];
    for a in (0..one.len()).rev() {
        for b in (0..two.len()).rev() {
            common[a][b] = match one[a] == two[b] {
                true => common[a + 1][b + 1] + 1,
                false => common[a + 1][b].max(common[a][b + 1]),
            };
        }
    }
    let mut out: Vec<(usize, usize, String)> = Vec::new();
    let (mut a, mut b) = (0, 0);
    let mut open = false;
    while a < one.len() || b < two.len() {
        if a < one.len() && b < two.len() && one[a] == two[b] {
            at += one[a].len();
            (a, b) = (a + 1, b + 1);
            open = false;
            continue;
        }
        if !open {
            out.push((at, at, String::new()));
            open = true;
        }
        let last = out.len() - 1;
        if b == two.len() || a < one.len() && common[a + 1][b] >= common[a][b + 1] {
            at += one[a].len();
            out[last].1 = at;
            a += 1;
        } else {
            out[last].2.push_str(two[b]);
            b += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A returned address is read whole: `return p + (n - m);` of an `int`
    /// function reads the low half of it alone, one of an `int *` does not.
    /// The words of a type stand in any order, as debug information and
    /// people write them; what is not read is no integer.
    #[test]
    fn the_result_is_an_integer_where_the_function_returns_one() {
        let types = [
            "int",
            "uint64_t",
            "int8_t",
            "char",
            "signed char",
            "unsigned char",
            "short",
            "short int",
            "short unsigned int",
            "unsigned short",
            "unsigned int",
            "unsigned",
            "long int",
            "long unsigned int",
            "unsigned long",
            "long long int",
            "long long unsigned int",
            "int long unsigned long",
            "const int",
            "int const",
            "unsigned const short volatile int",
        ];
        for ty in types {
            for name in [
                "f",
                "__cdecl f",
                "list<int, 3>::at",
                "list<int *, 3>::at",
                "counted::operator*",
                "counted::operator()",
                "counted::operator int *",
                "<lambda_1>::operator()",
                "A::B::~B",
            ] {
                let (ret, _) = header_parts(&format!("{ty} {name}(int n) {{")).unwrap();
                assert_eq!(ret.as_deref(), Some(ty), "{ty} {name}");
            }
            for lead in [
                "*f",
                "**f",
                "&f",
                "&&f",
                "* f",
                "*const *f",
                "*const f",
                "*__cdecl f",
                "&__cdecl f",
                "__cdecl *f",
                "const *f",
                "*A::B::f",
                "*list<int, 3>::at",
                "*counted::operator()",
            ] {
                let (ret, _) = header_parts(&format!("{ty} {lead}(int n) {{")).unwrap();
                assert_eq!(ret, None, "{ty} {lead}");
            }
            let (ret, _) = header_parts(&format!("{ty} (*f(int n))(int) {{")).unwrap();
            assert_eq!(ret, None, "{ty}");
        }
        for lead in [
            "u16 *f",
            "u16 f",
            "enum X *f",
            "enum X f",
            "struct X *f",
            "const struct X *f",
            "struct A::B *f",
            "A::B *f",
            "struct list<int, 3> *f",
            "list<short unsigned int> *f",
            "long double f",
            "float f",
            "void f",
            "void *f",
            "auto f",
            "f",
            "A::operator int *",
            "int",
        ] {
            let (ret, _) = header_parts(&format!("{lead}(int n) {{")).unwrap();
            assert_eq!(ret, None, "{lead}");
        }
    }
}
