//! What the callees' prototypes say of the function's stack objects: a call
//! that passes the address `rsp - 0x28` to a parameter of type `T *` or
//! `T &` is given a `T` there (`crate::decompile::stack_types`).

use super::stack_life::{self, Access, Event, Mention, What};
use super::*;
use crate::decompile::stack_types::{ObjectType, Scalar};
use crate::types::decorated_params::{self, Decorated};
use std::collections::BTreeMap;

/// The largest object typed, in bytes, and the most members of one.
const MAX_OBJECT: u64 = 0x1000;
const MAX_MEMBERS: usize = 1024;
/// The most elements of an array named one by one.
const MAX_ELEMENTS: u64 = 64;

/// One call's word on the object at an address.
struct Given {
    ty: Ty,
    /// The callee is a constructor of the type: the object is one, or one
    /// that starts with it.
    built: bool,
    /// The argument after it is no size larger than the type.
    sized: bool,
}

/// What a call or a stored table says is at a place of the frame.
struct Claim {
    /// `None`: an object of a type that is not read.
    ty: Option<Ty>,
    /// It may lie inside the object it is a part of, by an offset the type
    /// does not say (`this` of a virtual function).
    moved: bool,
    /// The line, and where on it the argument starts and the call ends.
    line: usize,
    start: usize,
    at: usize,
    /// The object starts or ends there; `None` where the type says no more.
    life: Option<What>,
}

impl Context<'_> {
    /// Where the text of a call prints the argument of parameter `index` of
    /// `signature`: Microsoft x64 by position; System V the integer ones in
    /// the order of their registers, the floating-point ones after them.
    pub(super) fn printed_position(&self, signature: &Signature, index: usize) -> Option<usize> {
        let hidden = self.hidden_return(signature).ok()?;
        if self.abi.name == "win64" {
            return Some(index + usize::from(hidden.is_some_and(|at| index >= at)));
        }
        if self.abi.name != "sysv-x86_64" {
            return (hidden.is_none()
                && signature
                    .params
                    .get(..=index)?
                    .iter()
                    .all(|(_, ty)| integer_class(ty, &self.abi, &self.resolvers, 0)))
            .then_some(index);
        }
        let mut position = usize::from(hidden.is_some());
        for (_, ty) in signature.params.get(..index)? {
            if integer_class(ty, &self.abi, &self.resolvers, 0) {
                position += 1;
            } else if self.scalar(ty).is_none() {
                return None;
            }
        }
        // Past the registers the text lists the stack slots, of either kind.
        (position < 6 || position == index).then_some(position)
    }

    /// The prototype the decorated name of the function at `callee` spells,
    /// where the PDB has only its public symbol. Not where identical code
    /// folding left more than one name there.
    fn decorated(&self, callee: u64) -> Option<Decorated> {
        if self.abi.name != "win64" || self.callee_signature(callee).is_some() {
            return None;
        }
        let entry = self
            .set
            .get(store::PUBLIC, &annotations::address_key(callee))?;
        let value = store::unpack(&entry.value);
        if value["names"].as_u64() != Some(1) || !store::from_pdb(self.set, &value) {
            return None;
        }
        decorated_params::prototype(value["linkage_name"].as_str()?)
    }

    /// The class the function at `callee` is a member of, by a PDB's public
    /// symbol alone.
    fn member_of(&self, callee: u64) -> Option<Ty> {
        let entry = self
            .set
            .get(store::PUBLIC, &annotations::address_key(callee))?;
        let value = store::unpack(&entry.value);
        let class = scope_of(value["name"].as_str()?)?;
        Some(structure(class))
    }

    /// Names the constants a call whose arguments open at `after` of `text`
    /// passes for the enumerations in the decorated name of its `callee`:
    /// only where the call shows one integer for each parameter of the name,
    /// and so nothing the name leaves out moves them.
    pub(super) fn decorated_enumerators(
        &self,
        text: &str,
        after: usize,
        callee: u64,
        out: &mut Vec<LineEdit>,
    ) {
        let Some(Decorated {
            signature,
            whole: true,
        }) = self.decorated(callee)
        else {
            return;
        };
        let enums = |ty: &Ty| self.enum_of_type(ty).filter(|values| values.size == 4);
        if signature.variadic || !signature.params.iter().any(|(_, ty)| enums(ty).is_some()) {
            return;
        }
        let Some(spans) = call_arguments(text, after) else {
            return;
        };
        if spans.len() != signature.params.len()
            || spans
                .iter()
                .zip(&signature.params)
                .any(|(_, (_, ty))| !integer_class(ty, &self.abi, &self.resolvers, 0))
        {
            return;
        }
        for ((from, to), (_, ty)) in spans.into_iter().zip(&signature.params) {
            let argument = &text[from..to];
            let start = from + argument.len() - argument.trim_start().len();
            let argument = argument.trim();
            let Some((values, value)) = enums(ty).zip(literal_value(argument)) else {
                continue;
            };
            let Some(name) = self.free_enumerator(text, &values, value, values.size) else {
                continue;
            };
            self.note_unseen_fold(callee);
            out.push(LineEdit {
                start,
                end: start + argument.len(),
                text: name,
                kind: "enumerator",
                was: argument.to_owned(),
            });
        }
    }

    /// The types of the stack objects whose addresses the calls of the
    /// function pass, by their offset from the entry stack pointer. A place
    /// that is said to hold objects of two types anywhere in the function,
    /// neither of which is a part of the other, was used twice, and has
    /// neither; so has one that is used where the object it is said to hold
    /// has not begun or has ended (`stack_life`). `order` is that of the
    /// lines, `table_class` the class whose objects begin with the address of
    /// a table.
    pub(super) fn stack_types(
        &self,
        function: &[SourceLine],
        order: Option<&crate::types::places::Lines>,
        table_class: &dyn Fn(u64) -> Option<String>,
    ) -> BTreeMap<i64, ObjectType> {
        if !matches!(self.abi.name, "sysv-x86_64" | "win64") {
            return BTreeMap::new();
        }
        let code: Vec<(usize, &SourceLine)> = function
            .iter()
            .enumerate()
            .filter(|(_, line)| !line.text.starts_with("//"))
            .collect();
        if !code
            .iter()
            .any(|(_, line)| line.text.contains("rsp - ") || line.text.contains("&local_"))
        {
            return BTreeMap::new();
        }
        let mut given: BTreeMap<i64, Vec<Given>> = BTreeMap::new();
        let mut claims: Vec<(i64, Claim)> = Vec::new();
        let held = self.held_addresses(&code);
        let locals = stack_life::local_types(function.iter().map(|line| line.text.as_str()));
        let mut mentions: Vec<Mention> = Vec::new();
        for (index, line) in code {
            stack_life::mentions(index, line, &held, &locals, &mut mentions);
            if let Some((offset, class)) = stored_table(line, table_class) {
                let claim = Claim {
                    ty: Some(structure(&class)),
                    moved: false,
                    line: index,
                    start: line.text.len() - line.text.trim_start().len(),
                    at: line.text.len(),
                    life: Some(What::Base),
                };
                claims.push((offset, claim));
            }
            for token in &line.tokens {
                let Some(callee) = called(token) else {
                    continue;
                };
                let after = token.start as usize + usize::from(token.len);
                let Some(spans) = call_arguments(&line.text, after) else {
                    continue;
                };
                self.claimed(callee, (index, &line.text), &spans, &held, &mut claims);
                if self.folded(callee) {
                    continue;
                }
                let Some(signature) = self
                    .callee_signature(callee)
                    .or_else(|| Some(self.decorated(callee)?.signature))
                else {
                    continue;
                };
                for (index, (_, ty)) in signature.params.iter().enumerate() {
                    let Some(offset) = self
                        .printed_position(&signature, index)
                        .and_then(|position| spans.get(position))
                        .and_then(|&(from, to)| stack_address(&line.text[from..to]))
                    else {
                        continue;
                    };
                    let Some(object) = self.passed_object(ty) else {
                        continue;
                    };
                    let known = self.aggregate(&object).is_some_and(|def| {
                        def.kind == DefKind::Struct && !def.fields.is_empty() && !def.anonymous
                    }) && self
                        .size_of(&object)
                        .is_some_and(|size| (2..=MAX_OBJECT).contains(&size));
                    if !known {
                        continue;
                    }
                    let built = index == 0
                        && self.function_name(callee).is_some_and(|name| {
                            name.rsplit_once("::").is_some_and(|(class, function)| {
                                class.rsplit("::").next() == Some(function)
                            })
                        });
                    let beside = self
                        .printed_position(&signature, index)
                        .and_then(|position| spans.get(position + 1))
                        .and_then(|&(from, to)| literal_value(line.text[from..to].trim()));
                    let sized = beside.is_none_or(|size| {
                        self.size_of(&object).is_some_and(|bytes| size <= bytes)
                    });
                    given.entry(offset).or_default().push(Given {
                        ty: object,
                        built,
                        sized,
                    });
                }
            }
        }
        let declared = self.declared_objects();
        given.retain(|offset, _| {
            declared
                .range(..=offset)
                .next_back()
                .is_none_or(|(at, object)| offset - at >= object.bytes)
        });
        given
            .into_iter()
            .filter_map(|(offset, given)| {
                let types = given
                    .iter()
                    .map(|given| self.stack_object(&given.ty))
                    .collect::<Option<Vec<ObjectType>>>()?;
                let starts = |whole: &ObjectType, other: &ObjectType| {
                    whole == other
                        || whole
                            .parts
                            .iter()
                            .any(|(at, spelled, _)| *at == 0 && *spelled == other.spelled)
                };
                // The one that starts with each of the others.
                let index = types
                    .iter()
                    .position(|whole| types.iter().all(|other| starts(whole, other)))?;
                let whole = &types[index];
                if !claims
                    .iter()
                    .all(|(at, claim)| self.agrees(&given[index].ty, offset, claim, *at))
                {
                    return None;
                }
                if !order.is_some_and(|order| {
                    let mut events =
                        self.events(&given[index].ty, offset, function, &claims, &mentions);
                    let bytes = self.size_of(&given[index].ty).unwrap_or(1).max(1);
                    let place = (offset, offset.saturating_add_unsigned(bytes));
                    stack_life::one_object(place, &mut events, order)
                }) {
                    return None;
                }
                let ran = types
                    .iter()
                    .zip(&given)
                    .any(|(ty, given)| given.built && ty == whole);
                // The constructor of a class ran for a base, and the table of
                // the class went over the base's.
                if ran && table_stored(function, offset) {
                    return None;
                }
                let settled =
                    given.iter().all(|given| given.sized) && uses(function, offset) == given.len();
                Some((
                    offset,
                    ObjectType {
                        settled,
                        ..whole.clone()
                    },
                ))
            })
            .chain(declared)
            .collect()
    }

    /// The type of the object whose address a parameter of type `ty` passes.
    fn passed_object(&self, ty: &Ty) -> Option<Ty> {
        match self.strip(ty) {
            Ty::Pointer { to, .. } => Some(self.strip(&to)),
            // Microsoft x64 passes its address.
            by_value if self.abi.name == "win64" => Some(by_value),
            _ => None,
        }
    }

    /// Adds what a call of `callee` with the arguments `spans` of `text` says
    /// is at the places of the frame it is given: by its prototype, or by its
    /// decorated name. `held` are the variables that hold such an address.
    fn claimed(
        &self,
        callee: u64,
        (line, text): (usize, &str),
        spans: &[(usize, usize)],
        held: &HashMap<&str, Vec<i64>>,
        claims: &mut Vec<(i64, Claim)>,
    ) {
        let places: Vec<Vec<i64>> = spans
            .iter()
            .map(|&(from, to)| {
                let argument = without_casts(&text[from..to]);
                match stack_address(argument) {
                    Some(offset) => vec![offset],
                    None => held.get(argument).cloned().unwrap_or_default(),
                }
            })
            .collect();
        if places.iter().all(Vec::is_empty) {
            return;
        }
        let recorded = self.callee_signature(callee);
        let decorated = match recorded {
            Some(_) => None,
            None => self.decorated(callee),
        };
        let whole = recorded.is_some() || decorated.as_ref().is_some_and(|name| name.whole);
        let signature = recorded.or_else(|| decorated.map(|name| name.signature));
        let lives = self
            .function_name(callee)
            .and_then(|name| flow::life(&name))
            .map(|life| match life {
                flow::Life::Begins => What::Begins,
                flow::Life::Ends => What::Ends,
            });
        let result = signature
            .as_ref()
            .and_then(|signature| self.hidden_return(signature).ok()?);
        let mut claim = |position: usize, ty: Option<Ty>, moved: bool| {
            for &offset in places.get(position).into_iter().flatten() {
                let (from, to) = spans[position];
                let life = match position {
                    _ if result == Some(position) => Some(What::Begins),
                    0 => lives,
                    _ => None,
                };
                let claim = Claim {
                    ty: ty.clone(),
                    moved,
                    line,
                    start: from,
                    at: stack_life::call_end(text, to),
                    life,
                };
                claims.push((offset, claim));
            }
        };
        let mut read = 0;
        if let Some(signature) = &signature {
            if let (Ok(Some(position)), Some(ret)) = (self.hidden_return(signature), &signature.ret)
            {
                claim(position, Some(self.strip(ret)), false);
            }
            for (index, (_, ty)) in signature.params.iter().enumerate() {
                let Some(position) = self.printed_position(signature, index) else {
                    continue;
                };
                read = read.max(position + 1);
                match self.passed_object(ty) {
                    Some(object @ Ty::Named { .. }) => claim(position, Some(object), false),
                    // Bytes of any kind are passed as `char *`.
                    Some(object @ Ty::Base { .. })
                        if matches!(self.strip(ty), Ty::Pointer { .. })
                            && self.size_of(&object) > Some(1) =>
                    {
                        claim(position, Some(object), false);
                    }
                    Some(Ty::Void)
                        if index == 0 && !whole || index == 0 && self.undeclared(callee) =>
                    {
                        if let Some(class) = self.member_of(callee) {
                            claim(position, Some(class), true);
                        }
                    }
                    _ => {}
                }
            }
        }
        if whole || !self.undeclared(callee) {
            return;
        }
        if signature.is_none()
            && let Some(class) = self.member_of(callee)
        {
            claim(0, Some(class), true);
            read = 1;
        }
        for position in read..spans.len() {
            claim(position, None, false);
        }
    }

    /// What the lines of `function` do with an object of type `ty` at
    /// `offset`, by the calls that state a type and by the rest of the uses.
    fn events(
        &self,
        ty: &Ty,
        offset: i64,
        function: &[SourceLine],
        claims: &[(i64, Claim)],
        mentions: &[Mention],
    ) -> Vec<Event> {
        let end = offset.saturating_add_unsigned(self.size_of(ty).unwrap_or(1).max(1));
        let sure = |line: usize, at: usize| stack_life::sure(&function[line].text, at);
        let mut events = Vec::new();
        for (at, claim) in claims {
            let whole = *at == offset;
            let before = *at < offset
                && claim.ty.as_ref().is_some_and(|ty| {
                    at.saturating_add_unsigned(self.size_of(ty).unwrap_or(1)) > offset
                });
            if !whole && !before && !(offset..end).contains(at) {
                continue;
            }
            let own = claim
                .ty
                .as_ref()
                .is_some_and(|claimed| self.canonical(claimed, 0) == self.canonical(ty, 0));
            let what = match claim.life {
                Some(What::Base) if own => What::Begins,
                Some(life) if whole => life,
                _ if whole || before => What::Claims,
                _ => What::Uses,
            };
            events.push(Event {
                line: claim.line,
                at: claim.at,
                sure: sure(claim.line, claim.at),
                what,
                bytes: match (&claim.ty, claim.life) {
                    _ if claim.moved => None,
                    (_, Some(What::Base)) => Some((*at, at.saturating_add(8))),
                    (Some(ty), _) => self
                        .size_of(ty)
                        .map(|size| (*at, at.saturating_add_unsigned(size))),
                    (None, _) => None,
                },
                access: (claim.life == Some(What::Base)).then(|| Access {
                    store: true,
                    ty: String::new(),
                }),
            });
        }
        for mention in mentions {
            let last = mention.offset.saturating_add(mention.reach);
            let text = &function[mention.line].text;
            let given = |claim: &Claim| {
                claim.line == mention.line
                    && claim.start <= mention.start
                    && mention.start < claim.at
                    // The whole argument, or the store of a table.
                    && !text[claim.start..mention.start].contains(',')
                    && (mention.bytes.is_none() || claim.life == Some(What::Base))
            };
            if last <= offset
                || mention.offset >= end
                || claims
                    .iter()
                    .any(|(at, claim)| *at == mention.offset && given(claim))
            {
                continue;
            }
            events.push(Event {
                line: mention.line,
                at: mention.at,
                sure: sure(mention.line, mention.at),
                what: match mention.bytes {
                    Some(_) => What::Uses,
                    None => What::Loose,
                },
                bytes: Some((mention.offset, last)),
                access: mention.access.clone(),
            });
        }
        events
    }

    /// The variables of `code` that are given the address of a place of the
    /// frame, each with every such place: by an assignment, or as what a
    /// constructor returns.
    fn held_addresses<'c>(&self, code: &[(usize, &'c SourceLine)]) -> HashMap<&'c str, Vec<i64>> {
        let mut held: HashMap<&str, Vec<i64>> = HashMap::new();
        for (_, line) in code {
            let Some((target, value)) = line
                .text
                .trim()
                .strip_suffix(';')
                .and_then(|text| text.split_once(" = "))
            else {
                continue;
            };
            let name = target.rsplit([' ', '*', ')']).next().unwrap_or_default();
            if target.starts_with('*')
                || !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || name.starts_with("local_")
            {
                continue;
            }
            let built = || {
                let token = line.tokens.iter().find(|token| called(token).is_some())?;
                let callee = self.function_name(called(token)?)?;
                if self.abi.name != "win64" || flow::life(&callee) != Some(flow::Life::Begins) {
                    return None;
                }
                let after = token.start as usize + usize::from(token.len);
                let &(from, to) = call_arguments(&line.text, after)?.first()?;
                stack_address(without_casts(&line.text[from..to]))
            };
            if let Some(offset) = stack_address(without_casts(value)).or_else(built) {
                held.entry(name).or_default().push(offset);
            }
        }
        held
    }

    /// Whether a PDB has only the decorated name of the C++ function at
    /// `callee`.
    fn undeclared(&self, callee: u64) -> bool {
        self.callee_signature(callee).is_none()
            && self
                .set
                .get(store::PUBLIC, &annotations::address_key(callee))
                .is_some_and(|entry| {
                    store::unpack(&entry.value)["linkage_name"]
                        .as_str()
                        .is_some_and(|name| name.starts_with('?'))
                })
    }

    /// Whether an object of type `ty` at `offset` can be what `claim` says of
    /// the bytes at `at`: they lie outside of it, are a part of it, or it is
    /// a part of them.
    fn agrees(&self, ty: &Ty, offset: i64, claim: &Claim, at: i64) -> bool {
        let size = |ty: &Ty| self.size_of(ty).unwrap_or(1).max(1);
        if at >= offset {
            let within = at.abs_diff(offset);
            within >= size(ty)
                || claim.moved && within > 0
                || claim
                    .ty
                    .as_ref()
                    .is_some_and(|part| self.has_part(ty, part, within, 0))
        } else {
            let within = offset.abs_diff(at);
            claim.ty.as_ref().is_none_or(|claimed| {
                claim.moved || within >= size(claimed) || self.has_part(claimed, ty, within, 0)
            })
        }
    }

    /// Whether an object of type `whole` has one of type `part` at `at`: a
    /// base, a member or an element.
    fn has_part(&self, whole: &Ty, part: &Ty, at: u64, depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        let (whole, part) = (self.strip(whole), self.strip(part));
        if at == 0 && self.canonical(&whole, 0) == self.canonical(&part, 0) {
            return true;
        }
        match &whole {
            Ty::Array { of, .. } => self
                .size_of(of)
                .filter(|step| *step > 0)
                .is_some_and(|step| self.has_part(of, &part, at % step, depth + 1)),
            // `int *` to an `unsigned` or an enumeration.
            Ty::Base { .. }
            | Ty::Pointer { .. }
            | Ty::Named {
                kind: DefKind::Enum,
                ..
            } => {
                at == 0
                    && matches!(part, Ty::Base { .. })
                    && self.size_of(&whole) == self.size_of(&part)
            }
            _ => self.aggregate(&whole).is_some_and(|def| {
                def.fields
                    .iter()
                    .filter(|field| field.bits.is_none())
                    .any(|field| {
                        at.checked_sub(field.offset).is_some_and(|within| {
                            (within == 0 || Some(within) < self.size_of(&field.ty))
                                && self.has_part(&field.ty, &part, within, depth + 1)
                        })
                    })
            }),
        }
    }

    /// The structures and arrays the debug information places in the frame.
    fn declared_objects(&self) -> BTreeMap<i64, ObjectType> {
        let mut objects: BTreeMap<i64, ObjectType> = BTreeMap::new();
        let mut names: HashSet<String> = HashSet::new();
        for (&offset, var) in &self.slots {
            let ty = self.strip(&var.ty);
            let aggregate = match &ty {
                Ty::Array { count, .. } => count.is_some(),
                ty => self
                    .aggregate(ty)
                    .is_some_and(|def| def.kind == DefKind::Struct && !def.fields.is_empty()),
            };
            let Some(name) = var.name.as_deref().filter(|name| {
                !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit())
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    // The frame's own names.
                    && !["obj_", "slot_"].iter().any(|own| name.starts_with(own))
            }) else {
                continue;
            };
            if !aggregate || offset >= 0 || self.names_a_parameter(var) {
                continue;
            }
            let Some(mut object) = self.stack_object(&ty) else {
                continue;
            };
            let mut own = name.to_owned();
            for number in 2.. {
                if names.insert(own.clone()) {
                    break;
                }
                own = format!("{name}_{number}");
            }
            object.settled = true;
            object.variable = Some((own.clone(), c::render(&ty, &own)));
            objects.insert(offset, object);
        }
        objects
    }

    /// The members of the structure `ty` for the readable view's frame.
    fn stack_object(&self, ty: &Ty) -> Option<ObjectType> {
        let mut out = ObjectType {
            spelled: c::render(ty, "").trim().to_owned(),
            bytes: i64::try_from(self.size_of(ty)?).ok()?,
            scalars: BTreeMap::new(),
            parts: Vec::new(),
            shared: Vec::new(),
            settled: false,
            variable: None,
        };
        match ty {
            Ty::Array { .. } => self.object_member(ty, 0, "", 0, &mut out),
            _ => self.object_members(ty, 0, "", 0, &mut out),
        }
        out.shared = overlaps(std::mem::take(&mut out.shared));
        Some(out)
    }

    fn object_members(&self, ty: &Ty, at: i64, path: &str, depth: usize, out: &mut ObjectType) {
        let Some(def) = self.aggregate(ty).filter(|_| depth < 16) else {
            self.unread(ty, at, out);
            return;
        };
        for field in &def.fields {
            let Some(offset) = i64::try_from(field.offset)
                .ok()
                .and_then(|offset| at.checked_add(offset))
            else {
                continue;
            };
            if field.bits.is_some() || out.scalars.len() + out.parts.len() > MAX_MEMBERS {
                self.unread(&field.ty, offset, out);
                continue;
            }
            let name = match (path, field.name.as_str()) {
                (path, "") => path.to_owned(),
                ("", name) => name.to_owned(),
                (path, name) => format!("{path}.{name}"),
            };
            self.object_member(&field.ty, offset, &name, depth, out);
        }
    }

    /// Bytes of `out` with a bit-field, a union or a type the members are not
    /// read of: listed twice, as no one member's.
    fn unread(&self, ty: &Ty, at: i64, out: &mut ObjectType) {
        let bytes = self.size_of(ty).and_then(|size| i64::try_from(size).ok());
        let end = bytes.map_or(out.bytes, |bytes| at.saturating_add(bytes));
        out.shared.extend([(at, end), (at, end)]);
    }

    fn object_member(&self, ty: &Ty, at: i64, name: &str, depth: usize, out: &mut ObjectType) {
        let ty = self.strip(ty);
        let scalar = |spelled: String, enumeration: bool| {
            Some(Scalar {
                path: name.to_owned(),
                spelled,
                bytes: i64::try_from(self.size_of(&ty)?).ok()?,
                enumeration,
            })
        };
        let found = match &ty {
            Ty::Base { encoding, size, .. } => {
                let bits = u64::from(*size) * 8;
                let spelled = match encoding {
                    Encoding::Signed | Encoding::SignedChar if bits <= 64 => format!("int{bits}_t"),
                    Encoding::Unsigned | Encoding::UnsignedChar if bits <= 64 => {
                        format!("uint{bits}_t")
                    }
                    Encoding::Float if *size == 4 => "float".to_owned(),
                    Encoding::Float if *size == 8 => "double".to_owned(),
                    Encoding::Bool if *size == 1 => "bool".to_owned(),
                    _ => {
                        self.unread(&ty, at, out);
                        return;
                    }
                };
                scalar(spelled, false)
            }
            Ty::Pointer { reference, .. } if !reference => {
                scalar(c::render(&ty, "").trim().to_owned(), false)
            }
            Ty::Named {
                kind: DefKind::Enum,
                ..
            } => scalar(c::render(&ty, "").trim().to_owned(), true),
            Ty::Named {
                kind: DefKind::Struct,
                ..
            } => {
                if !name.is_empty() && self.aggregate(&ty).is_some_and(|def| !def.anonymous) {
                    out.parts
                        .push((at, c::render(&ty, "").trim().to_owned(), name.to_owned()));
                }
                self.object_members(&ty, at, name, depth + 1, out);
                return;
            }
            Ty::Array {
                of,
                count: Some(count),
            } if *count <= MAX_ELEMENTS && depth < 16 => {
                let Some(step) = self.size_of(of).and_then(|size| i64::try_from(size).ok()) else {
                    return;
                };
                for index in 0..*count as i64 {
                    if out.scalars.len() + out.parts.len() > MAX_MEMBERS {
                        self.unread(&ty, at, out);
                        return;
                    }
                    let Some(place) = index.checked_mul(step).and_then(|by| at.checked_add(by))
                    else {
                        return;
                    };
                    self.object_member(of, place, &format!("{name}[{index}]"), depth + 1, out);
                }
                return;
            }
            _ => {
                self.unread(&ty, at, out);
                return;
            }
        };
        if let Some(found) = found {
            out.shared.push((at, at.saturating_add(found.bytes)));
            out.scalars.entry(at).or_insert(found);
        }
    }
}

/// The bytes that more than one of `ranges` has, with all of the ranges that
/// share them: the alternatives of a union, which a PDB lists as members of
/// the structure where the union has no name.
fn overlaps(mut ranges: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    ranges.retain(|(start, end)| start < end);
    ranges.sort_unstable();
    let mut shared = Vec::new();
    let mut open: Option<(i64, i64, bool)> = None;
    for (start, end) in ranges {
        match &mut open {
            Some((_, last, twice)) if start < *last => {
                *last = end.max(*last);
                *twice = true;
            }
            _ => {
                shared.extend(open.filter(|open| open.2));
                open = Some((start, end, false));
            }
        }
    }
    shared.extend(open.filter(|open| open.2));
    shared
        .into_iter()
        .map(|(start, end, _)| (start, end))
        .collect()
}

fn structure(name: &str) -> Ty {
    Ty::Named {
        kind: DefKind::Struct,
        name: name.to_owned(),
    }
}

/// `text` without the casts and parentheses around all of it.
pub(super) fn without_casts(text: &str) -> &str {
    let mut text = text.trim();
    loop {
        if let Some(inner) = text
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
            .filter(|inner| !inner.contains(['(', ')']))
        {
            text = inner.trim();
            continue;
        }
        let Some((_, rest)) = text
            .strip_prefix('(')
            .and_then(|rest| rest.split_once(')'))
            .filter(|(cast, rest)| {
                !rest.is_empty()
                    && cast
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_ *:<>,".contains(&b))
            })
        else {
            return text;
        };
        text = rest.trim();
    }
}

/// The place of the frame `line` stores the table of a class in, and the
/// class.
fn stored_table(
    line: &SourceLine,
    table_class: &dyn Fn(u64) -> Option<String>,
) -> Option<(i64, String)> {
    let (target, value) = line.text.trim().split_once(" = ")?;
    let place = match target.strip_prefix("*(uint64_t*)(") {
        Some(rest) => stack_address(rest.strip_suffix(')')?)?,
        None => {
            let name = target.rsplit([' ', '*']).next()?;
            let name = name.strip_suffix(".field_0").unwrap_or(name);
            stack_address(&format!("&{name}"))?
        }
    };
    let address = line
        .tokens
        .iter()
        .find_map(|token| match token.entity {
            Some(EntityRef::Address { address }) => Some(address),
            _ => None,
        })
        .or_else(|| literal_value(without_casts(value.trim_end_matches(';'))))?;
    Some((place, table_class(address)?))
}

/// What a qualified C++ function name says before its last `::`: not one
/// among template arguments, nor in the name of an operator.
fn scope_of(name: &str) -> Option<&str> {
    let (mut depth, mut end, mut start) = (0usize, None, 0);
    for (at, c) in name.char_indices() {
        match c {
            _ if depth == 0 && name[start..].starts_with("operator") => break,
            '<' => depth += 1,
            '>' => depth = depth.checked_sub(1)?,
            ':' if depth == 0 && name[at..].starts_with("::") => {
                end = Some(at);
                start = at + 2;
            }
            _ => {}
        }
    }
    name.get(..end?).filter(|scope| !scope.is_empty())
}

/// The places of `text` that give the address `at` as `rsp - 0x28` or
/// `&local_28`, where each ends, but for the ones that only access the bytes
/// (`*(uint32_t*)(rsp - 0x28)`): those say themselves what they use.
fn addresses(text: &str, at: i64) -> Vec<usize> {
    let digits = format!("{:x}", at.unsigned_abs());
    let mut ends = Vec::new();
    for lead in ["rsp - 0x", "rsp - ", "&local_"] {
        for (start, _) in text.match_indices(&format!("{lead}{digits}")) {
            let end = start + lead.len() + digits.len();
            let accessed = text[..start].ends_with("*)(") && text[end..].starts_with(')')
                || lead == "&local_" && text[end..].starts_with('.');
            let decimal = lead == "rsp - " && at.unsigned_abs() > 9;
            if !decimal
                && !accessed
                && !text[end..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            {
                ends.push(end);
            }
        }
    }
    ends
}

/// How many times the text of `function` uses the address `at`.
fn uses(function: &[SourceLine], at: i64) -> usize {
    let code = |line: &&SourceLine| !line.text.starts_with("//");
    function
        .iter()
        .filter(code)
        .map(|line| addresses(&line.text, at).len())
        .sum()
}

/// Whether `function` stores the address of image data at `at`, as a
/// constructor stores its class's table of virtual functions.
fn table_stored(function: &[SourceLine], at: i64) -> bool {
    let digits = at.unsigned_abs();
    let places = [
        format!("*(uint64_t*)(rsp - {digits:#x}) = "),
        format!("*(uint64_t*)(rsp - {digits}) = "),
        format!("local_{digits:x}.field_0 = "),
        format!("local_{digits:x} = "),
    ];
    function.iter().any(|line| {
        let text = line.text.trim_start();
        places.iter().any(|place| {
            text.strip_prefix(place.as_str()).is_some_and(|value| {
                let value = value.strip_prefix("(uint64_t)").unwrap_or(value);
                value.starts_with('&') && !value.starts_with("&local_")
                    || literal_value(value.trim_end_matches(';'))
                        .is_some_and(|value| value > 0xffff)
            })
        })
    })
}

/// The offset of `rsp - 0x28` or of the variable `&local_28`, where that is
/// all of the argument.
pub(super) fn stack_address(argument: &str) -> Option<i64> {
    let argument = argument.trim();
    let value = match argument.strip_prefix("&local_") {
        Some(digits) => u64::from_str_radix(digits, 16).ok()?,
        None => literal_value(argument.strip_prefix("rsp - ")?)?,
    };
    i64::try_from(value).ok().map(|value| -value)
}

#[cfg(test)]
#[path = "stack_tests.rs"]
mod tests;
