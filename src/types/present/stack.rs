//! What the callees' prototypes say of the function's stack objects: a call
//! that passes the address `rsp - 0x28` to a parameter of type `T *` or
//! `T &` is given a `T` there (`crate::decompile::stack_types`).

use super::*;
use crate::decompile::stack_types::{ObjectType, Scalar};
use std::collections::BTreeMap;

/// The largest object typed, in bytes, and the most members of one.
const MAX_OBJECT: u64 = 0x1000;
const MAX_MEMBERS: usize = 1024;
/// The most elements of an array named one by one.
const MAX_ELEMENTS: u64 = 64;

/// One call's word on the object at an address.
struct Given {
    ty: Ty,
    /// The callee is a constructor of the type: the object is one, not a
    /// larger one that starts with it.
    built: bool,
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

    /// The types of the stack objects whose addresses the calls of the
    /// function pass, by their offset from the entry stack pointer.
    pub(super) fn stack_types(&self, function: &[SourceLine]) -> BTreeMap<i64, ObjectType> {
        let mut given: BTreeMap<i64, Vec<Given>> = BTreeMap::new();
        if !matches!(self.abi.name, "sysv-x86_64" | "win64") {
            return BTreeMap::new();
        }
        for line in function {
            if line.text.starts_with("//")
                || !["rsp - ", "&local_"]
                    .iter()
                    .any(|text| line.text.contains(text))
            {
                continue;
            }
            for token in &line.tokens {
                let Some(callee) = called(token) else {
                    continue;
                };
                let after = token.start as usize + usize::from(token.len);
                let Some(signature) = self.callee_signature(callee) else {
                    continue;
                };
                let Some(spans) = call_arguments(&line.text, after) else {
                    continue;
                };
                if self.folded(callee) {
                    continue;
                }
                for (index, (_, ty)) in signature.params.iter().enumerate() {
                    let Some(offset) = self
                        .printed_position(&signature, index)
                        .and_then(|position| spans.get(position))
                        .and_then(|&(from, to)| stack_address(&line.text[from..to]))
                    else {
                        continue;
                    };
                    let object = match self.strip(ty) {
                        Ty::Pointer { to, .. } => self.strip(&to),
                        // Microsoft x64 passes its address.
                        by_value if self.abi.name == "win64" => by_value,
                        _ => continue,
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
                    given
                        .entry(offset)
                        .or_default()
                        .push(Given { ty: object, built });
                }
            }
        }
        given
            .into_iter()
            .filter_map(|(offset, given)| {
                let built = given.iter().any(|given| given.built);
                let types: Vec<Option<ObjectType>> = given
                    .iter()
                    .filter(|given| given.built == built)
                    .map(|given| self.stack_object(&given.ty))
                    .collect::<Vec<_>>();
                let types: Vec<ObjectType> = types.into_iter().collect::<Option<_>>()?;
                // The one that starts with each of the others.
                let whole = types.iter().find(|whole| {
                    types.iter().all(|other| {
                        *other == **whole
                            || whole
                                .parts
                                .iter()
                                .any(|(at, spelled, _)| *at == 0 && *spelled == other.spelled)
                    })
                })?;
                Some((offset, whole.clone()))
            })
            .collect()
    }

    /// The members of the structure `ty` for the readable view's frame.
    fn stack_object(&self, ty: &Ty) -> Option<ObjectType> {
        let mut out = ObjectType {
            spelled: c::render(ty, "").trim().to_owned(),
            bytes: i64::try_from(self.size_of(ty)?).ok()?,
            scalars: BTreeMap::new(),
            parts: Vec::new(),
        };
        self.object_members(ty, 0, "", 0, &mut out);
        Some(out)
    }

    fn object_members(&self, ty: &Ty, at: i64, path: &str, depth: usize, out: &mut ObjectType) {
        let Some(def) = self.aggregate(ty).filter(|_| depth < 16) else {
            return;
        };
        for field in &def.fields {
            if field.bits.is_some() || out.scalars.len() + out.parts.len() > MAX_MEMBERS {
                continue;
            }
            let Some(offset) = i64::try_from(field.offset)
                .ok()
                .and_then(|offset| at.checked_add(offset))
            else {
                continue;
            };
            let name = match (path, field.name.as_str()) {
                (path, "") => path.to_owned(),
                ("", name) => name.to_owned(),
                (path, name) => format!("{path}.{name}"),
            };
            self.object_member(&field.ty, offset, &name, depth, out);
        }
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
                    _ => return,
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
            _ => return,
        };
        if let Some(found) = found {
            out.scalars.entry(at).or_insert(found);
        }
    }
}

/// The offset of `rsp - 0x28` or of the variable `&local_28`, where that is
/// all of the argument.
fn stack_address(argument: &str) -> Option<i64> {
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
