//! What the callees' prototypes say of the function's stack objects: a call
//! that passes the address `rsp - 0x28` to a parameter of type `T *` or
//! `T &` is given a `T` there (`crate::decompile::stack_types`). So does the
//! class of the table of virtual functions stored there, which a constructor
//! the compiler put in place leaves of a call, and the structure a callee
//! returns in memory of the caller.

use super::*;
use crate::decompile::stack_arguments::{Kind, Received};
use crate::decompile::stack_types::{ObjectType, Pointee, Scalar, Taken};
use crate::types::frame_writers::Says;
use std::collections::BTreeMap;

/// The largest object typed, in bytes, and the most members of one.
const MAX_OBJECT: u64 = 0x1000;
const MAX_MEMBERS: usize = 1024;
/// The most elements of an array named one by one.
const MAX_ELEMENTS: u64 = 64;

/// One call's word on the object at an address.
struct Given {
    ty: Ty,
    /// The callee is a constructor of the type, or the table of its virtual
    /// functions is stored there: the object is one, or one that starts with
    /// it.
    built: bool,
    /// The argument after it is no size larger than the type.
    sized: bool,
    source: Source,
    /// The callee is a destructor.
    ends: bool,
    line: usize,
}

/// What one argument that is the address of a place in the frame says of the
/// bytes the callee reaches there.
struct Reached {
    line: usize,
    offset: i64,
    bytes: Bytes,
}

enum Bytes {
    /// Those of an object of this type.
    Object(Ty),
    /// As many as a constant argument of `memset` and its like says.
    Counted(i64),
}

/// The call that says so.
struct Call {
    source: Source,
    constructor: bool,
    destructor: bool,
    line: usize,
}

/// What says so.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// A parameter of a function called by its address.
    Parameter,
    /// A parameter of a virtual function.
    Virtual,
    /// The callee returns it there: before and after, the place may be another
    /// object's.
    Result,
    /// The table of virtual functions stored there.
    Table,
    /// A copy of a constructor or destructor, by its name.
    Copy,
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
        let mut floats = 0;
        for (_, ty) in signature.params.get(..index)? {
            if integer_class(ty, &self.abi, &self.resolvers, 0) {
                position += 1;
            } else if self.scalar(ty).is_some() {
                floats += 1;
            } else {
                return None;
            }
        }
        // Past the registers the text lists the stack slots, of either kind:
        // a float has one where the eight registers for them are taken.
        (position < 6 || floats <= 8).then_some(position)
    }

    /// The parameters of the prototype `signature` that arrive on the stack
    /// and fit in a slot, under the names the header has for them.
    pub(super) fn stack_parameters(&self, signature: &Signature) -> BTreeMap<i64, Received> {
        let mut out = BTreeMap::new();
        for (place, index) in self.parameter_registers(signature) {
            let Some(offset) = place
                .strip_prefix("stack_")
                .and_then(|offset| i64::from_str_radix(offset, 16).ok())
            else {
                continue;
            };
            let Some((_, declared)) = signature.params.get(index) else {
                continue;
            };
            let ty = self.strip(declared);
            let kind = match &ty {
                Ty::Base { encoding, .. } => match encoding {
                    Encoding::Signed | Encoding::SignedChar => Kind::Integer { signed: true },
                    Encoding::Unsigned | Encoding::UnsignedChar => Kind::Integer { signed: false },
                    Encoding::Float => Kind::Float,
                    Encoding::Bool => Kind::Bool,
                    Encoding::Other => continue,
                },
                Ty::Named {
                    kind: DefKind::Enum,
                    ..
                } => Kind::Enumeration,
                Ty::Pointer {
                    reference: true, ..
                } => Kind::Reference,
                Ty::Pointer { .. } => Kind::Pointer,
                _ => continue,
            };
            let Some(bytes) = self.size_of(&ty).filter(|size| (1..=8).contains(size)) else {
                continue;
            };
            let name = self.display(place);
            if name == place {
                continue;
            }
            let received = Received {
                name,
                spelling: c::render(&ty, ""),
                bytes: bytes as i64,
                kind,
            };
            out.insert(offset, received);
        }
        out
    }

    /// The type and name of the 8 bytes at `word` from the stack pointer at the
    /// entry of the function at `entry`, where the one variable the debug
    /// information places in any of them is there, or a member of it that is
    /// no union's.
    pub(super) fn local_at(&mut self, entry: u64, word: i64) -> Option<(Ty, String)> {
        if entry != self.entry {
            return None;
        }
        let end = word.checked_add(8)?;
        let mut holding = self.slots.iter().filter(|&(&start, var)| {
            start < end
                && (self.size_of(&var.ty))
                    .and_then(|size| start.checked_add_unsigned(size))
                    .is_none_or(|past| word < past)
        });
        let (&start, var) = holding.next()?;
        if holding.next().is_some() || self.shared_slots.contains(&start) {
            return None;
        }
        let ty = var.ty.clone();
        let name = var.name.clone().unwrap_or_default();
        let at = u64::try_from(word - start).ok()?;
        let pointer = Ty::Pointer {
            to: Box::new(ty.clone()),
            size: self.abi.pointer_size,
            reference: false,
        };
        if at.checked_add(8)? > self.size_of(&ty)?
            || flow::Stated::shared(self, &pointer, word - start, 8)
        {
            return None;
        }
        let (ty, member) = self.member_type(&ty, word - start, 8)?;
        // The text reads the elements of a table of pointers as addresses: a
        // variable of its type would have a conversion at each of them.
        if let Ty::Pointer { to, .. } = self.strip(&ty)
            && matches!(self.strip(&to), Ty::Pointer { .. })
        {
            return None;
        }
        Some(
            if at == 0 && matches!(self.strip(&ty), Ty::Pointer { .. }) && member == "[0]" {
                (ty, name)
            } else {
                (ty, format!("{name}.{member}"))
            },
        )
    }

    /// What a callee does to the word [`Context::local_at`] tells the type of
    /// that takes the address at `at` as a pointer of type `taken`. It fills an
    /// object that has the word with what the object has there. One that ends
    /// before the word, or starts behind it, it fills alone; but in the bytes
    /// of the variable itself that has to be a part of the variable.
    pub(super) fn local_after(
        &mut self,
        entry: u64,
        word: i64,
        at: i64,
        taken: Option<&Ty>,
    ) -> Says {
        let (Some((ty, _)), Some((&start, var))) = (
            self.local_at(entry, word),
            self.slots.range(..=word).next_back(),
        ) else {
            return Says::Other;
        };
        let whole = var.ty.clone();
        let end = (self.size_of(&whole)).and_then(|size| start.checked_add_unsigned(size));
        if end.is_none_or(|end| at >= end) {
            return Says::Nothing;
        }
        let Some(Ty::Pointer { to, reference, .. }) = taken.map(|taken| self.strip(taken)) else {
            return Says::Other;
        };
        let to = self.strip(&to);
        let Some(size) = self.size_of(&to).filter(|&size| size > 0) else {
            return Says::Other;
        };
        let pointer_size = self.abi.pointer_size;
        let pointer = |to: &Ty| Ty::Pointer {
            to: Box::new(to.clone()),
            size: pointer_size,
            reference: false,
        };
        if at <= word && at.saturating_add_unsigned(size) > word {
            let there = (!flow::Stated::shared(self, &pointer(&to), word - at, 8))
                .then(|| self.member_type(&to, word - at, 8))
                .flatten();
            return match there {
                Some((there, _)) if flow::Stated::same(self, &there, &ty) => {
                    Says::Leaves { null: false }
                }
                _ => Says::Other,
            };
        }
        let alone = if at < start {
            // Of a pointer to a number nothing says how many there are.
            reference || self.aggregate(&to).is_some()
        } else {
            at == start && flow::Stated::begins(self, &pointer(&whole), &pointer(&to))
                || (self.member_type(&whole, at - start, size)).is_some_and(|(part, _)| {
                    self.canonical(&self.strip(&part), 0) == self.canonical(&to, 0)
                })
        };
        if !alone {
            Says::Other
        } else if at != start && flow::Stated::has_virtual(self, &pointer(&to), 0) {
            Says::Alone
        } else {
            Says::Nothing
        }
    }

    /// Whether the variable with the word [`Context::local_at`] tells the type
    /// of begins with the address of its class's table, and where it begins:
    /// what is stored there makes an object anew.
    pub(super) fn local_table(&self, word: i64) -> Option<i64> {
        let (&start, var) = self.slots.range(..=word).next_back()?;
        let pointer = Ty::Pointer {
            to: Box::new(var.ty.clone()),
            size: self.abi.pointer_size,
            reference: false,
        };
        (start < word && flow::Stated::has_virtual(self, &pointer, 0)).then_some(start)
    }

    /// The pointer `signature` says that argument `index` of the text is: a
    /// parameter, or the place of a result returned in memory.
    pub(super) fn argument_of(&self, signature: &Signature, index: usize) -> Option<Ty> {
        let pointer = |to: Ty| Ty::Pointer {
            to: Box::new(to),
            size: self.abi.pointer_size,
            reference: false,
        };
        if self.hidden_return(signature).ok()? == Some(index) {
            return signature.ret.clone().map(pointer);
        }
        let at = (0..signature.params.len())
            .find(|&at| self.printed_position(signature, at) == Some(index))?;
        let ty = signature.params[at].1.clone();
        match self.strip(&ty) {
            Ty::Pointer { .. } => Some(ty),
            // Microsoft x64 passes the address of a copy.
            Ty::Named {
                kind: DefKind::Struct | DefKind::Union,
                ..
            } if self.abi.name == "win64" && !matches!(self.size_of(&ty), Some(1 | 2 | 4 | 8)) => {
                Some(pointer(ty))
            }
            _ => None,
        }
    }

    /// The types of the stack objects whose addresses the calls of the
    /// function pass, by their offset from the entry stack pointer. The lines
    /// of `solved` have types of their own.
    pub(super) fn stack_types(
        &mut self,
        function: &[SourceLine],
        solved: &flow::Solved,
    ) -> BTreeMap<i64, ObjectType> {
        let mut given: BTreeMap<i64, Vec<Given>> = BTreeMap::new();
        let mut reached: Vec<Reached> = Vec::new();
        // The classes whose tables are stored at a place, None for the address
        // of anything else, and whether it is all of what a constant names.
        let mut stored: BTreeMap<i64, Vec<(usize, Option<Ty>, bool)>> = BTreeMap::new();
        // The places where the address of a function is stored: no object of a
        // known class begins with one.
        let mut functions: HashSet<i64> = HashSet::new();
        if !matches!(self.abi.name, "sysv-x86_64" | "win64") {
            return BTreeMap::new();
        }
        for (index, line) in function.iter().enumerate() {
            let text = line.text.as_str();
            if text.starts_with("//")
                || !["rsp - ", "local_"]
                    .iter()
                    .any(|place| text.contains(place))
            {
                continue;
            }
            functions.extend(function_stored(text));
            if let Some((offset, table, whole)) = table_stored(text) {
                let class = table.and_then(|table| self.class_of_table(table));
                if class.is_some() || whole {
                    stored
                        .entry(offset)
                        .or_default()
                        .push((index, class, whole));
                }
            }
            for token in &line.tokens {
                let Some(callee) = called(token) else {
                    continue;
                };
                let after = token.start as usize + usize::from(token.len);
                if self.folded(callee) {
                    continue;
                }
                let name = self.function_name(callee).unwrap_or_default();
                reached.extend(counted_bytes(&name, text, after, index));
                let (class, own) = name.rsplit_once("::").unwrap_or_default();
                let last = class.rsplit("::").next().unwrap_or_default();
                let call = |source| Call {
                    source,
                    constructor: !own.is_empty() && own == last,
                    destructor: own.starts_with('~'),
                    line: index,
                };
                if let Some(signature) = self.callee_signature(callee) {
                    let call = call(Source::Parameter);
                    self.objects_given(text, after, &signature, &call, &mut given, &mut reached);
                } else if let Some((own, _)) = own.split_once("_copy_")
                    && own.trim_start_matches('~') == last
                {
                    // g++ has a constructor for the object as a base; the
                    // types know its name alone.
                    let this = Ty::Pointer {
                        to: Box::new(Ty::Named {
                            kind: DefKind::Struct,
                            name: class.to_owned(),
                        }),
                        size: 8,
                        reference: false,
                    };
                    let signature = Signature {
                        params: vec![("this".to_owned(), this)],
                        ..Default::default()
                    };
                    let call = Call {
                        constructor: own == last,
                        ..call(Source::Copy)
                    };
                    self.objects_given(text, after, &signature, &call, &mut given, &mut reached);
                }
            }
            if !text.contains("(*") {
                continue;
            }
            // Asked for the types only: nothing of the line is shown yet.
            let used = self.used_types.clone();
            let before = self.place_types(solved, Some(index));
            let at = line.source.as_ref().map(|source| source.address);
            let source = std::mem::replace(&mut self.source, at);
            let calls: Vec<(usize, Signature)> = (text.match_indices("(*"))
                .filter_map(|(open, _)| self.virtual_signature(text, open))
                .collect();
            self.source = source;
            self.leave_types(before);
            self.used_types = used;
            let call = Call {
                source: Source::Virtual,
                constructor: false,
                destructor: false,
                line: index,
            };
            for (after, signature) in calls {
                self.objects_given(text, after, &signature, &call, &mut given, &mut reached);
            }
        }
        for offset in stored.keys() {
            given.entry(*offset).or_default();
        }
        let fields = declared_fields(function);
        let used: Vec<(usize, Use)> = (function.iter().enumerate())
            .flat_map(|(line, text)| {
                let uses = stack_uses(&text.text, &fields);
                uses.into_iter().map(move |used| (line, used))
            })
            .collect();
        let mut declared = self.declared_objects();
        for (&offset, object) in &mut declared {
            object.bounded = self.bounded(offset, object.bytes, &used, &reached);
        }
        given.retain(|offset, _| {
            declared
                .range(..=offset)
                .next_back()
                .is_none_or(|(at, object)| offset - at >= object.bytes)
        });
        given
            .into_iter()
            .filter_map(|(offset, mut given)| {
                let stored = stored.remove(&offset).unwrap_or_default();
                let calls = given.len();
                let uses = uses(function, offset);
                given.extend(
                    stored
                        .iter()
                        .filter_map(|(line, ty, _)| Some((*line, ty.clone()?)))
                        .map(|(line, ty)| Given {
                            ty,
                            built: true,
                            sized: true,
                            source: Source::Table,
                            ends: false,
                            line,
                        }),
                );
                let object = match stored.iter().all(|(_, class, _)| class.is_some())
                    && !functions.contains(&offset)
                {
                    true => self.agreed(&given, None, uses == calls),
                    false => None,
                }
                // A copy of a constructor may take the type away, not give it.
                .filter(|object| {
                    let said = given.iter().filter(|given| given.source != Source::Copy);
                    said.filter_map(|given| self.stack_object(&given.ty))
                        .any(|said| said.spelled == object.spelled)
                })
                .filter(|object| self.is_one(object, offset, &given, &used));
                // Objects of several classes, or of one not known: the
                // functions called by their address decide alone.
                let object = object.or_else(|| {
                    given.retain(|given| given.source == Source::Parameter);
                    self.agreed(
                        &given,
                        Some(stored.iter().any(|(_, _, whole)| *whole)),
                        uses == given.len(),
                    )
                })?;
                Some((offset, object))
            })
            .chain(declared)
            .collect()
    }

    /// What the functions that the function calls take, where the types say
    /// so. Two callees of one name agree or say nothing.
    pub(super) fn taken(&self, function: &[SourceLine]) -> Taken {
        let mut taken = Taken::new();
        for line in function {
            if line.text.starts_with("//") || !line.text.contains("rsp") {
                continue;
            }
            for token in &line.tokens {
                let from = token.start as usize;
                let Some(callee) = called(token) else {
                    continue;
                };
                // As the text shows it in the end, but for a number behind it.
                let name = crate::annotations::present::function_shown(self.set, callee)
                    .or_else(|| self.function_name(callee))
                    .or_else(|| {
                        let own = line.text.get(from..from + usize::from(token.len))?;
                        Some(own.to_owned())
                    })
                    .unwrap_or_default();
                let signature = (!self.folded(callee))
                    .then(|| self.callee_signature(callee))
                    .flatten()
                    .unwrap_or_default();
                let mut found = Vec::new();
                for (index, (_, ty)) in signature.params.iter().enumerate() {
                    let Some(position) = self.printed_position(&signature, index) else {
                        continue;
                    };
                    if found.len() <= position {
                        found.resize(position + 1, None);
                    }
                    if let Ty::Pointer {
                        to,
                        reference: false,
                        ..
                    } = self.strip(ty)
                    {
                        let own = self.strip(&to);
                        found[position] = Some(Pointee {
                            spelled: c::render(&own, "").trim().to_owned(),
                            exact: self.fixed_width(&own),
                            constant: self.qualifiers(&to).is_some_and(|(constant, _)| constant),
                            bytes: self.size_of(&own).and_then(|size| i64::try_from(size).ok()),
                        });
                    }
                }
                taken
                    .entry(name)
                    .and_modify(|known: &mut Vec<Option<Pointee>>| {
                        known.truncate(found.len());
                        for (known, found) in known.iter_mut().zip(&found) {
                            if known != found {
                                *known = None;
                            }
                        }
                    })
                    .or_insert(found);
            }
        }
        taken
    }

    /// The type of `<stdint.h>` that `ty` is another name of. `char` and
    /// `wchar_t` are types of their own, and so is the one of `long` and
    /// `long long` that `int64_t` is not.
    pub(super) fn fixed_width(&self, ty: &Ty) -> Option<&'static str> {
        let Ty::Base { name, .. } = ty else {
            return None;
        };
        let microsoft = self.abi.name == "win64";
        Some(match name.as_str() {
            "signed char" => "int8_t",
            "unsigned char" => "uint8_t",
            "short" => "int16_t",
            "unsigned short" => "uint16_t",
            "int" => "int32_t",
            "unsigned int" => "uint32_t",
            "long" if !microsoft => "int64_t",
            "unsigned long" if !microsoft => "uint64_t",
            "long long" if microsoft => "int64_t",
            "unsigned long long" if microsoft => "uint64_t",
            _ => return None,
        })
    }

    /// Whether the text shows every use of the bytes at `offset` to be of an
    /// `object`: the place may be another one's before or after. Its address
    /// goes to calls in `given` only, whole members are read and written, and
    /// nothing is read, in the order of the text, that the function stored
    /// since the last of these calls: what a callee has not had may be
    /// something else.
    fn is_one(
        &self,
        object: &ObjectType,
        offset: i64,
        given: &[Given],
        used: &[(usize, Use)],
    ) -> bool {
        let own = |given: &Given| c::render(&given.ty, "").trim() == object.spelled;
        let end = offset.saturating_add(object.bytes);
        let mut life = Life {
            object,
            at: offset,
            table: given.iter().any(|given| self.starts_with_table(&given.ty)),
            live: false,
            stored: false,
            own: None,
        };
        let mut calls: Vec<&Given> = (given.iter())
            .filter(|given| given.source != Source::Table)
            .collect();
        for &(line, used) in used {
            let fits = match used {
                Use::Load(from, to) if from < end && offset < to => life.load(from, to),
                Use::Store(from, to) if from < end && offset < to => {
                    match given.iter().find(|given| {
                        given.source == Source::Table && given.line == line && from == offset
                    }) {
                        Some(table) => {
                            life.table_stored(own(table));
                            true
                        }
                        None => life.store(from, to),
                    }
                }
                Use::Address(at) if at == offset => {
                    match calls.iter().position(|given| given.line == line) {
                        Some(call) => {
                            let call = calls.remove(call);
                            life.given(call, own(call), call.ends)
                        }
                        None => false,
                    }
                }
                Use::Address(at) | Use::Index(at) => at < offset || at >= end,
                _ => true,
            };
            if !fits {
                return false;
            }
        }
        calls.is_empty() && !life.stored
    }

    /// The one type of the object all of `given` are about. `stored`: whether
    /// a table that is of none of them is stored there; None where all that
    /// is known of the place must agree. `known`: they are all the uses
    /// of its address.
    fn agreed(&self, given: &[Given], stored: Option<bool>, known: bool) -> Option<ObjectType> {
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
        // The one that starts with each of the others, or with each
        // whose constructor ran where the place is used again.
        let of = |built: bool| {
            types.iter().find(|whole| {
                types
                    .iter()
                    .zip(given)
                    .all(|(other, given)| built && !given.built || starts(whole, other))
            })
        };
        let constructed = given.iter().any(|given| given.built);
        let whole = of(false).or_else(|| of(true).filter(|_| constructed && stored.is_some()))?;
        let ran = types
            .iter()
            .zip(given)
            .any(|(ty, given)| given.built && ty == whole);
        // The constructor of a class ran for a base, and the table of the class
        // went over the base's.
        if ran && stored == Some(true) {
            return None;
        }
        let settled = known
            && given.iter().all(|given| given.sized)
            && types.iter().all(|other| starts(whole, other));
        Some(ObjectType {
            settled,
            ..whole.clone()
        })
    }

    /// What the call of a function of `signature`, whose arguments follow
    /// `after` in `text`, says of the stack objects it is `given`.
    fn objects_given(
        &self,
        text: &str,
        after: usize,
        signature: &Signature,
        call: &Call,
        given: &mut BTreeMap<i64, Vec<Given>>,
        reached: &mut Vec<Reached>,
    ) {
        let Some(spans) = call_arguments(text, after) else {
            return;
        };
        let hidden = self.hidden_return(signature).ok().flatten();
        let result = hidden.and_then(|position| {
            let ty = self.strip(signature.ret.as_ref()?);
            Some((position, ty, false, false, Source::Result))
        });
        let parameters = signature.params.iter().enumerate();
        let objects = parameters.filter_map(|(index, (_, ty))| {
            let object = match self.strip(ty) {
                Ty::Pointer { to, .. } => self.strip(&to),
                // Microsoft x64 passes its address. At these sizes the
                // argument may be the value, a pointer it is made of; a class
                // with a copy constructor, which has an address too, is not
                // told from it.
                by_value
                    if self.abi.name == "win64"
                        && !matches!(self.size_of(&by_value), Some(1 | 2 | 4 | 8)) =>
                {
                    by_value
                }
                _ => return None,
            };
            let position = self.printed_position(signature, index)?;
            let (built, ends) = (
                call.constructor && index == 0,
                call.destructor && index == 0,
            );
            Some((position, object, built, ends, call.source))
        });
        // What stands in the text past the parameters the callee does not get.
        let taken = signature.params.len() + usize::from(hidden.is_some());
        if self.abi.name == "win64" && !signature.variadic && self.hidden_return(signature).is_ok()
        {
            reached.extend((spans.iter().skip(taken)).filter_map(|&(from, to)| {
                Some(Reached {
                    line: call.line,
                    offset: noted_address(&text[from..to])?,
                    bytes: Bytes::Counted(0),
                })
            }));
        }
        for (position, ty, built, ends, source) in objects.chain(result) {
            if let Some(offset) =
                (spans.get(position)).and_then(|&(from, to)| noted_address(&text[from..to]))
            {
                reached.push(Reached {
                    line: call.line,
                    offset,
                    bytes: Bytes::Object(ty.clone()),
                });
            }
            let Some(offset) = spans
                .get(position)
                .and_then(|&(from, to)| stack_address(&text[from..to]))
            else {
                continue;
            };
            if !self.framed(&ty) {
                continue;
            }
            let beside = (spans.get(position + 1))
                .and_then(|&(from, to)| literal_value(text[from..to].trim()));
            let sized =
                beside.is_none_or(|size| self.size_of(&ty).is_some_and(|bytes| size <= bytes));
            given.entry(offset).or_default().push(Given {
                ty,
                built,
                sized,
                source,
                ends,
                line: call.line,
            });
        }
    }

    /// Whether every callee that is given an address in the variable of the
    /// debug information at `offset`, of `bytes` bytes, reaches no byte beside
    /// it as far as the types tell. So each use of such an address is an
    /// argument for an object that is a part of the variable: a larger one, a
    /// `void *`, or a callee without a prototype may be about more. What the
    /// debug information names as two variables can be the parts of one object
    /// (`auto [first, second] = make();`): `make` is given the address of the
    /// first for all of it, and a callee may go on from the first to the whole,
    /// or from the second back to it. So no callee is given an address in a
    /// variable that another one lies next to as two members do.
    fn bounded(&self, offset: i64, bytes: i64, used: &[(usize, Use)], reached: &[Reached]) -> bool {
        let Some(variable) = self.slots.get(&offset) else {
            return false;
        };
        let end = offset.saturating_add(bytes);
        let beside = self.slots.iter().any(|(&other, var)| {
            other != offset
                && match self
                    .size_of(&var.ty)
                    .and_then(|size| i64::try_from(size).ok())
                {
                    Some(size) if other < offset => {
                        self.follows(other.saturating_add(size), offset, &variable.ty)
                    }
                    Some(_) => self.follows(end, other, &var.ty),
                    None => true,
                }
        });
        let within = |reached: &&Reached| match &reached.bytes {
            Bytes::Counted(size) => *size <= end - reached.offset,
            Bytes::Object(ty) => {
                let size = self.size_of(ty).and_then(|size| i64::try_from(size).ok());
                size.is_some_and(|size| size <= end - reached.offset)
                    && !beside
                    && self.has_part(&variable.ty, reached.offset - offset, ty, 0)
            }
        };
        used.iter().all(|&(line, use_of)| match use_of {
            Use::Address(at) if (offset..end).contains(&at) => {
                let of = |other: &(usize, Use)| {
                    other.0 == line && matches!(other.1, Use::Address(other) if other == at)
                };
                let uses = used.iter().filter(|other| of(other)).count();
                let known = (reached.iter())
                    .filter(|reached| reached.line == line && reached.offset == at)
                    .filter(within);
                known.count() >= uses
            }
            _ => true,
        })
    }

    /// Whether a variable of `ty` at `at` is where a member of `ty` would be
    /// after one that ends at `end`, at an alignment `ty` may have: one that
    /// divides its size. A PDB does not say which it has.
    fn follows(&self, end: i64, at: i64, ty: &Ty) -> bool {
        let mut element = self.strip(ty);
        while let Ty::Array { of, .. } = &element {
            element = self.strip(of);
        }
        let Some(size) = self.size_of(&element) else {
            return true;
        };
        // The stack pointer at entry is 8 below a multiple of 16.
        [1, 2, 4, 8, 16].iter().any(|&align: &i64| {
            size.is_multiple_of(align.unsigned_abs())
                && (end + 8 + align - 1).div_euclid(align) * align == at + 8
        })
    }

    /// Whether an object of `ty` has one of `part` at `at`, or is one.
    fn has_part(&self, ty: &Ty, at: i64, part: &Ty, depth: usize) -> bool {
        let ty = self.strip(ty);
        if at == 0 && ty == *part {
            return true;
        }
        if depth >= 16 {
            return false;
        }
        if let Ty::Array { of, count } = &ty {
            let size = self.size_of(of).and_then(|size| i64::try_from(size).ok());
            let Some(size) = size.filter(|&size| size > 0) else {
                return false;
            };
            let within = count.is_some_and(|count| i128::from(at / size) < i128::from(count));
            return within && self.has_part(of, at % size, part, depth + 1);
        }
        self.aggregate(&ty).is_some_and(|def| {
            def.fields.iter().any(|field| {
                let from = i64::try_from(field.offset).ok();
                let at = from.and_then(|from| at.checked_sub(from));
                field.bits.is_none()
                    && at.is_some_and(|at| at >= 0 && self.has_part(&field.ty, at, part, depth + 1))
            })
        })
    }

    /// Whether `ty` is a structure of known members and of a size the frame
    /// may show.
    fn framed(&self, ty: &Ty) -> bool {
        self.aggregate(ty).is_some_and(|def| {
            def.kind == DefKind::Struct && !def.fields.is_empty() && !def.anonymous
        }) && self
            .size_of(ty)
            .is_some_and(|size| (2..=MAX_OBJECT).contains(&size))
    }

    /// The class whose objects begin with the address `table`, by the type
    /// information before the table.
    fn class_of_table(&self, table: u64) -> Option<Ty> {
        let ty = Ty::Named {
            kind: DefKind::Struct,
            name: self.neighbours?.table_class(table)?,
        };
        (self.framed(&ty) && self.starts_with_table(&ty)).then_some(ty)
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
                    && !["obj_", "slot_", "arr_"].iter().any(|own| name.starts_with(own))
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
            object.fixed = self.qualifiers(&var.ty) != Some((false, false));
            object.variable = Some((own.clone(), c::render(&ty, &own)));
            object.sole = !self.shared_slots.contains(&offset)
                && self.slots.iter().all(|(&other, var)| {
                    let ends = || {
                        i64::try_from(self.size_of(&var.ty)?)
                            .ok()
                            .and_then(|bytes| other.checked_add(bytes))
                    };
                    other == offset
                        || other >= offset + object.bytes
                        || other < offset && ends().is_some_and(|end| end <= offset)
                });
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
            sole: false,
            bounded: false,
            counted: false,
            fixed: false,
        };
        match ty {
            Ty::Array { .. } => self.object_member(ty, 0, ("", false), 0, &mut out),
            _ => self.object_members(ty, 0, ("", false), 0, &mut out),
        }
        out.shared = overlaps(std::mem::take(&mut out.shared));
        Some(out)
    }

    /// `held`: they are of a `const` or `volatile` object.
    fn object_members(
        &self,
        ty: &Ty,
        at: i64,
        (path, held): (&str, bool),
        depth: usize,
        out: &mut ObjectType,
    ) {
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
            self.object_member(&field.ty, offset, (&name, held), depth, out);
        }
    }

    /// Bytes of `out` with a bit-field, a union or a type the members are not
    /// read of: listed twice, as no one member's.
    fn unread(&self, ty: &Ty, at: i64, out: &mut ObjectType) {
        let bytes = self.size_of(ty).and_then(|size| i64::try_from(size).ok());
        let end = bytes.map_or(out.bytes, |bytes| at.saturating_add(bytes));
        out.shared.extend([(at, end), (at, end)]);
    }

    fn object_member(
        &self,
        ty: &Ty,
        at: i64,
        (name, held): (&str, bool),
        depth: usize,
        out: &mut ObjectType,
    ) {
        let held = held || self.qualifiers(ty) != Some((false, false));
        let ty = self.strip(ty);
        let scalar = |spelled: String, enumeration: bool| {
            Some(Scalar {
                path: name.to_owned(),
                declared: Some(c::render(&ty, "").trim().to_owned()).filter(|own| *own != spelled),
                spelled,
                bytes: i64::try_from(self.size_of(&ty)?).ok()?,
                enumeration,
                qualified: held,
                constants: self
                    .enum_of_type(&ty)
                    .map(|values| values.enumerators.into())
                    .unwrap_or_default(),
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
                self.object_members(&ty, at, (name, held), depth + 1, out);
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
                    self.object_member(
                        of,
                        place,
                        (&format!("{name}[{index}]"), held),
                        depth + 1,
                        out,
                    );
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

/// What happens to one place, in the order of the text.
struct Life<'o> {
    /// The object the place is taken for, where it is, and whether it begins
    /// with the address of a table.
    object: &'o ObjectType,
    at: i64,
    table: bool,
    /// A callee has had it, and it has not ended.
    live: bool,
    /// The function has stored to it since.
    stored: bool,
    /// Whether the last table or constructor is the class's own, not that of
    /// a base. None before the first.
    own: Option<bool>,
}

impl Life<'_> {
    /// Whether `[from, to)` is whole members, or of what no one member has.
    fn has(&self, from: i64, to: i64) -> bool {
        let (mut at, to) = (from - self.at, to - self.at);
        let free = |at: i64| {
            let mut shared = self.object.shared.iter();
            shared.find(|&&(from, to)| from <= at && at < to)
        };
        while at < to {
            if let Some(member) = self.object.scalars.get(&at)
                && at + member.bytes <= to
            {
                at += member.bytes;
            } else if let Some(&(_, end)) = free(at) {
                at = end;
            } else {
                return self.table && at == 0 && to == 8;
            }
        }
        true
    }

    fn load(&self, from: i64, to: i64) -> bool {
        self.live && !self.stored && self.has(from, to)
    }

    fn store(&mut self, from: i64, to: i64) -> bool {
        self.stored = true;
        !(self.table && from == self.at) && self.has(from, to)
    }

    /// The table of the class (`own`) or of a base is stored.
    fn table_stored(&mut self, own: bool) {
        self.live &= !own;
        self.own = Some(own);
    }

    /// A callee takes its address, for an object of the type (`own`) or of
    /// one it begins with. `ends`: it is a destructor.
    fn given(&mut self, given: &Given, own: bool, ends: bool) -> bool {
        if ends {
            // It may store the table of its class again first.
            let fits = (self.live || self.own.is_some()) && !self.stored;
            (self.live, self.own) = (false, None);
            return fits;
        }
        if given.source == Source::Result {
            let fits = own && !self.stored;
            (self.live, self.stored) = (true, false);
            return fits;
        }
        if given.built {
            let fits = !self.stored;
            (self.live, self.own) = (own, Some(own));
            return fits;
        }
        let fits = match self.own {
            Some(last) => last,
            None => own && !self.table,
        };
        (self.live, self.stored) = (true, false);
        fits
    }
}

/// One use a line makes of a place on the stack.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Use {
    /// Bytes read, `[from, to)`.
    Load(i64, i64),
    Store(i64, i64),
    /// The address itself, given to a callee or kept, or bytes whose number
    /// the text does not say.
    Address(i64),
    /// An address from here on, by an index.
    Index(i64),
}

/// The types of what the lines of `function` declare: of a member of a
/// structure, `s_5000_1.field_8`, and of a variable, `local_28`.
fn declared_fields(function: &[SourceLine]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut open: Option<&str> = None;
    for line in function {
        let text = line.text.trim();
        if let Some(tag) = (text.strip_prefix("struct ")).and_then(|text| text.strip_suffix(" {")) {
            open = Some(tag);
        } else if text.starts_with('}') {
            open = None;
        } else if let Some(at) = text.rfind([' ', '*'])
            && let Some(name) = text[at + 1..].strip_suffix(';')
            && let ty = text[..=at].trim()
            && !ty.contains(['=', '(', ','])
        {
            match open {
                Some(tag) => out.insert(format!("{tag}.{name}"), ty.to_owned()),
                None if name.starts_with("local_") => out.insert(name.to_owned(), ty.to_owned()),
                None => None,
            };
        } else if let Some((place, _)) = text.split_once(" = ")
            && let Some((ty, name)) = place.rsplit_once(' ')
            && name.starts_with("local_")
            && !ty.contains(['=', '(', ','])
        {
            out.insert(name.to_owned(), ty.to_owned());
        }
    }
    out
}

/// The uses `text` makes of the stack, the loads and addresses before the
/// stores. `fields`: the types of the members of the structures the text
/// declares and of its variables, `s_5000_1.field_8`, `local_28`.
fn stack_uses(text: &str, fields: &HashMap<String, String>) -> Vec<Use> {
    let text = crate::decompile::stack_objects::without_comments(text);
    let text = text.trim_end().trim_end_matches(';');
    let mut out = Vec::new();
    if text.trim_start().starts_with("//") {
        return out;
    }
    // Where the parts of `a = b = c` end, but for the last.
    let targets: Vec<usize> = text.match_indices(" = ").map(|(at, _)| at).collect();
    let access =
        |out: &mut Vec<Use>, from: i64, bytes: Option<i64>, (start, end): (usize, usize)| {
            let Some(bytes) = bytes else {
                out.push(Use::Address(from));
                return;
            };
            let to = from.saturating_add(bytes);
            let rest = &text[end..];
            let target = targets.contains(&end);
            // `x += 1`, `x++`, `++x`
            let changed = !target
                && (rest.starts_with("++") || rest.starts_with("--") || {
                    let sign = rest.trim_start_matches(|c: char| " +-*/%&|^<>".contains(c));
                    rest.starts_with(' ')
                        && sign.starts_with("= ")
                        && !rest.starts_with(" = ")
                        && ![" <= ", " >= "].iter().any(|than| rest.starts_with(than))
                })
                || text[..start].ends_with(['+', '-'])
                    && (text[..start].ends_with("++") || text[..start].ends_with("--"));
            if !target {
                out.push(Use::Load(from, to));
            }
            if target || changed {
                out.push(Use::Store(from, to));
            }
        };
    // `*(uint32_t*)` before `start`: its bytes and where it starts.
    let cast = |start: usize| -> Option<(Option<i64>, usize)> {
        let open = text[..start].strip_suffix("*)")?.rfind("*(")?;
        let ty = &text[open + 2..start - 2];
        (!ty.contains(['(', ')'])).then(|| (spelled_bytes(ty), open))
    };
    for (start, _) in text.match_indices("rsp - ") {
        if start > 0 && is_word(text.as_bytes()[start - 1]) {
            continue;
        }
        let number = start + "rsp - ".len();
        let length = text[number..].bytes().take_while(|&b| is_word(b)).count();
        let end = number + length;
        let Some(at) = literal_value(&text[number..end]).and_then(|at| i64::try_from(at).ok())
        else {
            out.push(Use::Index(i64::MIN));
            continue;
        };
        let rest = &text[end..];
        if rest.starts_with(" + ") || rest.starts_with(" - ") {
            out.push(Use::Index(index_base(-at, rest)));
        } else if let Some((bytes, open)) = text[..start]
            .strip_suffix('(')
            .and_then(|before| cast(before.len()))
            && rest.starts_with(')')
        {
            access(&mut out, -at, bytes, (open, end + 1));
        } else {
            out.push(Use::Address(-at));
        }
    }
    for (start, _) in text.match_indices("local_") {
        if start > 0 && is_word(text.as_bytes()[start - 1]) {
            continue;
        }
        let end = start + text[start..].bytes().take_while(|&b| is_word(b)).count();
        let name = &text[start..end];
        let Ok(at) = i64::from_str_radix(&name["local_".len()..], 16) else {
            out.push(Use::Index(i64::MIN));
            continue;
        };
        let (mut at, mut end, mut ty) = (-at, end, fields.get(name).cloned());
        // `.field_8`
        if let Some(field) = text[end..].strip_prefix('.') {
            let field = &field[..field.bytes().take_while(|&b| is_word(b)).count()];
            end += 1 + field.len();
            let offset = field.strip_prefix("field_");
            match offset.and_then(|offset| i64::from_str_radix(offset, 16).ok()) {
                Some(offset) => at += offset,
                None => {
                    out.push(Use::Index(at));
                    continue;
                }
            }
            ty = ty
                .and_then(|ty| ty.strip_prefix("struct ").map(str::to_owned))
                .and_then(|tag| fields.get(&format!("{tag}.{field}")).cloned());
        }
        let rest = &text[end..];
        if rest.starts_with(['.', '[']) {
            out.push(Use::Index(at));
            continue;
        }
        // The declaration alone, `uint8_t local_28[8]` too.
        let declared = text[..start].trim();
        if !declared.is_empty()
            && rest.is_empty()
            && declared.ends_with(|c: char| c == '*' || is_word(c as u8))
            && !declared.contains(['(', '=', ','])
            && !["return", "goto", "case"].contains(&declared)
            && !declared.starts_with("return ")
        {
            continue;
        }
        if text[..start].ends_with('&') {
            match cast(start - 1) {
                Some((bytes, open)) => access(&mut out, at, bytes, (open, end)),
                None if rest.starts_with(" + ") => out.push(Use::Index(at)),
                None => out.push(Use::Address(at)),
            }
            continue;
        }
        access(
            &mut out,
            at,
            ty.as_deref().and_then(spelled_bytes),
            (start, end),
        );
    }
    out.sort_by_key(|used| matches!(used, Use::Store(..)));
    out
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The bytes of a number, a `float`, `double` or pointer by its spelling.
fn spelled_bytes(ty: &str) -> Option<i64> {
    let ty = ty.trim();
    let ty = ty.strip_prefix("const ").unwrap_or(ty);
    if ty.ends_with('*') {
        return Some(8);
    }
    i64::try_from(fields::spelling_bytes(ty)?).ok()
}

/// `-0x18` of `rsp - 0x38 + v1 * 4 + 0x20`, where `rest` is what follows the
/// first number: the constants added on the same level.
fn index_base(mut at: i64, rest: &str) -> i64 {
    let (mut depth, mut sign, mut last) = (0, 1, 0);
    for word in rest.split_inclusive([' ', '(', ')']) {
        let (word, end) = word.split_at(word.trim_end_matches([' ', '(', ')']).len());
        if depth == 0 && !word.is_empty() {
            match word {
                "+" => sign = 1,
                "-" => sign = -1,
                // Neither of its sides is added as it is.
                "*" => (at, sign) = (at.saturating_sub(last), 0),
                _ => {
                    let value = literal_value(word).filter(|_| end != "(");
                    let value = value.and_then(|value| i64::try_from(value).ok());
                    last = value.unwrap_or(0).saturating_mul(sign);
                    at = at.saturating_add(last);
                }
            }
        }
        match end {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            break;
        }
    }
    at
}

/// The place on the stack, by its offset, to which `text` stores the address
/// of image data, as a constructor stores its class's table of virtual
/// functions, that address where the text says it, and whether it is of what
/// has a name there and not of a part of it.
fn table_stored(text: &str) -> Option<(i64, Option<u64>, bool)> {
    let (offset, value) = stored_first(text)?;
    // `(uint64_t)&g_5000`, `((uint64_t)&g_5000 + 0x10) /* 0x5010 */`.
    let (value, noted) = match value
        .strip_suffix(" */")
        .and_then(|value| value.split_once(" /* "))
    {
        Some((value, noted)) => (value, literal_value(noted)),
        None => (value, None),
    };
    let value = value
        .strip_prefix('(')
        .filter(|_| noted.is_some())
        .unwrap_or(value);
    let value = value.strip_prefix("(uint64_t)").unwrap_or(value);
    if let Some(address) = literal_value(value) {
        return (address > 0xffff).then_some((offset, Some(address), true));
    }
    let name = value
        .strip_prefix('&')
        .filter(|_| !value.starts_with("&local_"))?;
    let address = noted.or_else(|| u64::from_str_radix(name.strip_prefix("g_")?, 16).ok());
    Some((offset, address, noted.is_none()))
}

/// The place on the stack, by its offset, to which `text` stores the address
/// of a function: `*(uint64_t*)(rsp - 0x28) = (uint64_t)sub_5000;`.
fn function_stored(text: &str) -> Option<i64> {
    let (offset, value) = stored_first(text)?;
    value.starts_with("(uint64_t)sub_").then_some(offset)
}

/// The place on the stack, by its offset, of an object whose first eight bytes
/// `text` stores, and what it stores.
fn stored_first(text: &str) -> Option<(i64, &str)> {
    let (place, value) = text.trim().strip_suffix(';')?.split_once(" = ")?;
    let place = match place.strip_prefix("*(uint64_t*)(") {
        Some(place) => place.strip_suffix(')')?.to_owned(),
        None => format!("&{}", place.strip_suffix(".field_0").unwrap_or(place)),
    };
    Some((stack_address(&place)?, value))
}

/// [`stack_address`] of an argument with a note: `/*?*/ rsp - 0x28`.
fn noted_address(argument: &str) -> Option<i64> {
    stack_address(&crate::decompile::stack_objects::without_comments(argument))
}

/// The bytes `memset`, `memcpy`, `memmove` and `memcmp` (`name`) reach at the
/// addresses in the frame they are given, where the size is a constant.
fn counted_bytes(name: &str, text: &str, after: usize, line: usize) -> Vec<Reached> {
    let places = match name {
        "memset" => 1,
        "memcpy" | "memmove" | "memcmp" => 2,
        _ => return Vec::new(),
    };
    let Some(spans) = call_arguments(text, after).filter(|spans| spans.len() == 3) else {
        return Vec::new();
    };
    let argument = |place: usize| &text[spans[place].0..spans[place].1];
    let Some(bytes) = literal_value(argument(2).trim()).and_then(|size| i64::try_from(size).ok())
    else {
        return Vec::new();
    };
    (0..places)
        .filter_map(|place| {
            Some(Reached {
                line,
                offset: noted_address(argument(place))?,
                bytes: Bytes::Counted(bytes),
            })
        })
        .collect()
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
