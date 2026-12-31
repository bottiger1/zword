//! Members of base classes, by their own name.
//!
//! The readers call the base classes of a type `__base_0`, `__base_1`: the
//! source has no name for them, and writes `p->id` for what is
//! `p->__base_0.__base_0.id`. So does the text, where the class and all its
//! bases have one member of the name and nothing else that is called so. Only
//! a PDB says that.

use std::rc::Rc;

use super::{Context, PathStep, path_text};
use crate::types::layout::ScaledStep;
use crate::types::model::{DefKind, Ty, TypeDef};

/// The most classes looked at for one name.
const MAX_CLASSES: usize = 256;

/// A step to a member, by its name, or into an array.
pub(super) trait Step {
    fn member(&self) -> Option<&str>;
}

impl Step for PathStep {
    fn member(&self) -> Option<&str> {
        match self {
            PathStep::Field(name) => Some(name),
            PathStep::Index(_) => None,
        }
    }
}

impl Step for ScaledStep {
    fn member(&self) -> Option<&str> {
        match self {
            ScaledStep::Field(name) => Some(name),
            ScaledStep::Index { .. } => None,
        }
    }
}

pub(super) fn is_base(name: &str) -> bool {
    name.strip_prefix("__base_").is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

impl Context<'_> {
    /// The members named `name` of `def`, its bases and the structures
    /// without a name of their own among its members, whose members count
    /// as its own; None past [`MAX_CLASSES`], and where one of them has the
    /// name for something else (a static member, an enumerator, a type or a
    /// function hides the base's member), or that is not known.
    fn members_named(&self, def: &TypeDef, name: &str, left: &mut usize) -> Option<usize> {
        *left = left.checked_sub(1)?;
        // Its own name is one of its names. `_vptr.S` can be none in C++.
        let own = def.name.split('<').next().unwrap_or("");
        if !name.contains('.')
            && (def.other_names.as_ref()?.iter().any(|other| other == name)
                || own.rsplit("::").next() == Some(name))
        {
            return None;
        }
        let mut count = 0;
        for field in &def.fields {
            if field.name == name {
                count += 1;
            } else if is_base(&field.name) {
                count += self.members_named(&*self.aggregate(&field.ty)?, name, left)?;
            } else if field.name.is_empty()
                && let Some(inner) = self.aggregate(&field.ty)
            {
                count += self.members_named(&inner, name, left)?;
            }
        }
        Some(count)
    }

    /// Whether `name` is one member of `def` and its bases.
    pub(super) fn one_member(&self, def: &TypeDef, name: &str) -> bool {
        let key = (def.name.clone(), name.to_owned());
        if let Some(known) = self.one_member.borrow().get(&key) {
            return *known;
        }
        let one = def.kind == DefKind::Struct
            && def.all_members()
            && self.members_named(def, name, &mut { MAX_CLASSES }) == Some(1);
        self.one_member.borrow_mut().insert(key, one);
        one
    }

    /// `path` from `def` without the bases it passes to a member the source
    /// names without them.
    pub(super) fn without_bases<S: Step>(&self, def: &TypeDef, path: Vec<S>) -> Vec<S> {
        if !path.iter().any(|step| step.member().is_some_and(is_base)) {
            return path;
        }
        let mut dropped = vec![false; path.len()];
        let mut here = Some(Rc::new(def.clone()));
        // Arrays between the class and the next member.
        let mut array: Option<Ty> = None;
        // The class the run of bases starts in, and its first step.
        let mut run: Option<(Rc<TypeDef>, usize)> = None;
        for (at, step) in path.iter().enumerate() {
            let Some(name) = step.member() else {
                if let Some(ty) = array.take() {
                    match self.strip(&ty) {
                        Ty::Array { of, .. } => {
                            here = self.aggregate(&of);
                            array = Some(*of);
                        }
                        _ => here = None,
                    }
                }
                run = None;
                continue;
            };
            let Some(class) = here else {
                break;
            };
            if is_base(name) {
                run.get_or_insert_with(|| (class.clone(), at));
            } else if let Some((from, first)) = run.take()
                && self.one_member(&from, name)
            {
                dropped[first..at].fill(true);
            }
            let ty = class
                .fields
                .iter()
                .find(|field| field.name == name)
                .map(|field| field.ty.clone());
            here = ty.as_ref().and_then(|ty| self.aggregate(ty));
            array = ty;
        }
        let mut dropped = dropped.into_iter();
        path.into_iter()
            .filter(|_| !dropped.next().unwrap_or_default())
            .collect()
    }

    /// The same for a path from what a pointer to `ty` points to.
    pub(super) fn without_bases_from<S: Step>(&self, ty: &Ty, path: Vec<S>) -> Vec<S> {
        let mut ty = self.strip(ty);
        while let Ty::Array { of, .. } = ty {
            ty = self.strip(&of);
        }
        match self.aggregate(&ty) {
            Some(def) => self.without_bases(&def, path),
            None => path,
        }
    }

    /// `path` from `ty` as the text after `->`.
    pub(super) fn member_text(&self, ty: &Ty, path: Vec<PathStep>) -> String {
        let shown = path_text("", &self.without_bases_from(ty, path), false);
        match shown.strip_prefix('.') {
            Some(member) => member.to_owned(),
            None => shown,
        }
    }
}
