//! Calls of a function the debug information gives several names.
//!
//! A linker may leave one copy of several functions with equal code
//! (`/OPT:ICF`, `--icf=all`). The address then says nothing of which the
//! source calls. The object a member function is called on does: of
//! `Alpha::sum` and `Beta::total` only the first takes an `Alpha *`.
//!
//! Such a call gets the one name that fits, where the debug information
//! lists every function there, and what it says of the object the call
//! passes leaves one ([`Context::fitting`]). Any other keeps the name the set
//! has. The class is evidence and no proof: C casts between structures that
//! begin alike, as a message and its kinds. So the text marks both
//! (`crate::annotations::one_of`).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::references::shown;
use super::{
    Context, DefKind, LineEdit, Resolver, SourceLine, TokenKind, Ty, annotations, bases,
    call_arguments, called, globals, name_end, store,
};
use crate::decompile::tokens::Token;
use crate::types::model::Field;

/// The most classes and members looked at for one relation.
const MAX_STEPS: usize = 512;

/// The names a function's text has for what it calls and for its variables.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    /// The name before the arguments of each call, in the order of the text,
    /// and the address of the function, None for a variable: two calls of one
    /// function may have two names, and a variable and two functions one.
    pub calls: Vec<(String, Option<u64>)>,
    /// The functions whose address is a value.
    pub values: BTreeMap<String, u64>,
    pub variables: BTreeSet<String>,
}

/// Whether `token` is a variable whose value `line` calls: `(*fill)(id)`, as the
/// text without types has it, or `fill(id)`.
pub(crate) fn calls_variable(line: &SourceLine, token: &Token) -> bool {
    let start = token.start as usize;
    let rest = &line.text[start + usize::from(token.len)..];
    matches!(token.kind, TokenKind::Param | TokenKind::Local)
        && (rest.starts_with('(') || rest.starts_with(")(") && line.text[..start].ends_with("(*"))
}

impl Context<'_> {
    /// Names the functions the calls of `lines` call, by the class of the
    /// object where only one of several takes it, and returns the names the
    /// text has. `whole`: the lines are all of the function.
    pub(super) fn settle_callees(
        &self,
        lines: &[SourceLine],
        edits: &mut [Vec<LineEdit>],
        whole: bool,
    ) -> Shown {
        let mut names = Shown::default();
        let mut named: Vec<(usize, Option<usize>, LineEdit)> = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            let own = &edits[index];
            for token in &line.tokens {
                let start = token.start as usize;
                let end = start + usize::from(token.len);
                let Some(was) = line.text.get(start..end) else {
                    continue;
                };
                let call = line.text[end..].starts_with('(');
                let Some(callee) = called(token) else {
                    if calls_variable(line, token) {
                        names.calls.push((self.display(was), None));
                    }
                    continue;
                };
                let edit = (own.iter()).position(|edit| {
                    edit.kind == "function_name" && start <= edit.start && edit.end <= end
                });
                let name = edit.map_or(was, |edit| own[edit].text.as_str());
                if callee == self.entry || self.set.function_name(callee).is_some() {
                    if call {
                        names.calls.push((name.to_owned(), Some(callee)));
                    }
                    continue;
                }
                let fits = (whole.then(|| self.one_of(callee)).flatten())
                    .and_then(|all| self.fitting(&all, (index, end), lines, edits))
                    .filter(|fits| {
                        fits == name || !self.labels.borrow().names_another(fits, callee)
                    });
                // The class is evidence and no proof: C casts between
                // structures that begin alike. So this name is marked too.
                let shown = fits.as_deref().unwrap_or(name).to_owned();
                if call {
                    names.calls.push((shown, Some(callee)));
                } else {
                    names.values.insert(shown, callee);
                }
                let Some(fits) = fits else {
                    continue;
                };
                if fits != name {
                    named.push((
                        index,
                        edit,
                        LineEdit {
                            start,
                            end,
                            text: fits,
                            kind: "function_name",
                            was: was.to_owned(),
                        },
                    ));
                }
            }
        }
        for (index, edit, new) in named {
            match edit {
                Some(edit) => edits[index][edit].text = new.text,
                // Behind what is put before the name.
                None => {
                    let at = edits[index].partition_point(|edit| edit.start <= new.start);
                    edits[index].insert(at, new);
                }
            }
        }
        // The functions whose addresses the text has as values.
        for address in self.function_values.borrow().iter() {
            if let Some(name) = self.function_label(*address) {
                names.values.insert(name, *address);
            }
        }
        names.variables = self.variable_names(lines);
        names
    }

    /// The names the text has for the function's variables.
    fn variable_names(&self, lines: &[SourceLine]) -> BTreeSet<String> {
        let display = |name: &str| store::in_text::shown(self.set, name);
        let slots = (self.slots.iter()).filter_map(|(offset, var)| self.shown_slot(*offset, var));
        let mut names: BTreeSet<String> = (self.parameter_names.keys())
            .map(|register| self.stated_name(register))
            .chain(self.vars.keys().map(|register| self.display(register)))
            .chain(slots)
            .map(|name| display(&name))
            .collect();
        for line in lines {
            names.extend(line.tokens.iter().filter_map(|token| {
                let at = token.start as usize;
                matches!(token.kind, TokenKind::Param | TokenKind::Local)
                    .then(|| line.text.get(at..at + usize::from(token.len)))?
                    .map(str::to_owned)
            }));
        }
        if let Some(entry) = (self.set).get(store::SIGNATURE, &annotations::address_key(self.entry))
            && let Some(params) = store::unpack(&entry.value)["params"].as_array()
        {
            let params = params.iter().filter_map(|param| param["name"].as_str());
            names.extend(params.map(display));
        }
        names
    }

    /// What the set says of the functions at `callee`, where it lists all of
    /// several.
    fn one_of(&self, callee: u64) -> Option<Value> {
        let entry = self
            .set
            .get(store::SIGNATURE, &annotations::address_key(callee))?;
        // Without unpacking every callee's entry.
        if (entry.value["packed"].as_str()).is_some_and(|packed| !packed.contains("one_of_all")) {
            return None;
        }
        let value = store::unpack(&entry.value);
        (value["one_of_all"] == true
            && value["folded_return_differs"] != true
            && value["folded_passing_differs"] != true)
            .then(|| value.into_owned())
    }

    /// The name, as texts print it, of the one function of `all` that the
    /// call on line `index`, whose arguments begin at `after`, can be of.
    fn fitting(
        &self,
        all: &Value,
        (index, after): (usize, usize),
        lines: &[SourceLine],
        edits: &[Vec<LineEdit>],
    ) -> Option<String> {
        // The object is the first argument.
        if self.hidden_return(&store::in_text::signature_from_json(self.set, all).ok()?) != Ok(None)
        {
            return None;
        }
        let line = &lines[index];
        let shown = shown(line, &edits[index]);
        let open = shown.place(after, line)?;
        let &(from, to) = call_arguments(&shown.text, open)?.first()?;
        let argument = shown.text.get(from..to)?.trim();
        let object = self.known_object(argument, lines, edits)?;
        let mut fits = all["one_of"].as_array()?.iter().filter(|row| {
            (store::in_text::ty_from_json(self.set, &row["takes"]).ok())
                .is_none_or(|takes| self.may_take(&takes, &object))
        });
        let row = fits.next()?;
        // One that takes no class is no evidence; overloads have one name.
        if row["takes"].is_null() || fits.any(|other| other["name"] != row["name"]) {
            return None;
        }
        Some(store::in_text::shown(self.set, row["name"].as_str()?))
    }

    /// The class of the object `text` is the address of, by the function's
    /// own prototype: a parameter the text does not write, or a member
    /// reached from one. None for a function whose own prototype may be
    /// another's, and behind a union or a member that shares its bytes.
    fn known_object(
        &self,
        text: &str,
        lines: &[SourceLine],
        edits: &[Vec<LineEdit>],
    ) -> Option<Ty> {
        let own = self
            .set
            .get(store::SIGNATURE, &annotations::address_key(self.entry))?;
        let own = store::unpack(&own.value);
        if own["source"] != store::DEBUG_INFO
            || ["folded", "forced", "untyped", "params_unpaired"]
                .iter()
                .any(|why| !own[why].is_null())
        {
            return None;
        }
        let (text, address) = match text.strip_prefix('&') {
            Some(text) => (text, true),
            None => (text, false),
        };
        let end = name_end(text.as_bytes(), 0);
        let (root, mut rest) = text.split_at(end);
        let param = (own["params"].as_array()?.iter()).find(|param| {
            (param["name"].as_str())
                .is_some_and(|name| store::in_text::shown(self.set, name) == root)
        })?;
        if root.is_empty() || written(root, lines, edits) {
            return None;
        }
        let mut ty = store::in_text::ty_from_json(self.set, &param["type"]).ok()?;
        while !rest.is_empty() {
            let (object, after) = if let Some(after) = rest.strip_prefix("->") {
                let Ty::Pointer { to, .. } = self.strip(&ty) else {
                    return None;
                };
                (*to, after)
            } else {
                (ty, rest.strip_prefix('.')?)
            };
            let (name, left) = after.split_at(name_end(after.as_bytes(), 0));
            ty = self.lone_member(&object, name, &mut { MAX_STEPS })?;
            rest = left;
        }
        let object = match (address, self.strip(&ty)) {
            (true, ty) => ty,
            (false, Ty::Pointer { to, .. }) => *to,
            _ => return None,
        };
        self.aggregate(&object)
            .is_some()
            .then(|| self.canonical(&object, 0))
    }

    /// The type of the member `name` of `ty` or of a base of it, where no
    /// other member there has a byte of it.
    fn lone_member(&self, ty: &Ty, name: &str, left: &mut usize) -> Option<Ty> {
        *left = left.checked_sub(1)?;
        let def = self
            .aggregate(ty)
            .filter(|def| def.kind == DefKind::Struct && !def.members_cut)?;
        let Some(at) = def.fields.iter().position(|field| field.name == name) else {
            return (def
                .fields
                .iter()
                .filter(|field| bases::is_base(&field.name)))
            .find_map(|base| self.lone_member(&base.ty, name, left));
        };
        let end = |field: &Field| Some(field.offset + self.size_of(&field.ty)?);
        let member = &def.fields[at];
        let to = end(member)?;
        let alone = def.fields.iter().enumerate().all(|(index, other)| {
            index == at || other.offset >= to || end(other).is_some_and(|end| end <= member.offset)
        });
        (alone && member.bits.is_none()).then(|| member.ty.clone())
    }

    /// Whether a function that takes a pointer `takes` first may be called on
    /// an object of the class `object`: that class, one that begins with the
    /// other or shares its start with it, and one not known.
    fn may_take(&self, takes: &Ty, object: &Ty) -> bool {
        let Ty::Pointer { to, .. } = self.strip(takes) else {
            return true;
        };
        let to = self.canonical(&to, 0);
        if to == *object {
            return true;
        }
        let mut left = MAX_STEPS;
        let (Some(one), Some(other)) =
            (self.starts(&to, &mut left), self.starts(object, &mut left))
        else {
            return true;
        };
        one.iter().any(|class| other.contains(class))
    }

    /// Whether the debug information has another definition of the name of
    /// `ty`: which of them a prototype means is not known.
    fn has_namesake(&self, ty: &Ty) -> bool {
        let Ty::Named { kind, name } = ty else {
            return false;
        };
        name.contains('#')
            || (self.resolvers)
                .definition(*kind, &format!("{name}#2"))
                .is_some()
    }

    /// Whether an object of the class `ty` has no member. None where that is
    /// not known.
    fn is_empty(&self, ty: &Ty, left: &mut usize) -> Option<bool> {
        *left = left.checked_sub(1)?;
        let def = self.aggregate(ty)?;
        for field in &def.fields {
            if !bases::is_base(&field.name) || !self.is_empty(&field.ty, left)? {
                return Some(false);
            }
        }
        Some(true)
    }

    /// The classes at the start of an object of the class `ty`, itself first:
    /// its bases and members there, and theirs. None where one is not known.
    fn starts(&self, ty: &Ty, left: &mut usize) -> Option<Vec<Ty>> {
        let mut found = vec![ty.clone()];
        let mut at = 0;
        while let Some(ty) = found.get(at).cloned() {
            at += 1;
            let def = self.aggregate(&ty)?;
            // A class without members can be the base of a class at the
            // place of each other base of it.
            if def.declaration_only
                || def.members_cut
                || self.has_namesake(&ty)
                || self.is_empty(&ty, left)?
            {
                return None;
            }
            for field in def.fields.iter().filter(|field| field.offset == 0) {
                *left = left.checked_sub(1)?;
                let mut inner = self.canonical(&field.ty, 0);
                while let Ty::Array { of, .. } = inner {
                    inner = self.canonical(&of, 0);
                    // Bytes may be the room of an object of another class.
                    if self.size_of(&inner) == Some(1) {
                        return None;
                    }
                }
                match &inner {
                    Ty::Named {
                        kind: DefKind::Struct | DefKind::Union,
                        ..
                    } => {
                        if !found.contains(&inner) {
                            found.push(inner);
                        }
                    }
                    Ty::Unknown { .. } => return None,
                    _ => {}
                }
            }
        }
        Some(found)
    }
}

/// Whether the text shown may write the variable `name`: a statement that
/// assigns or steps it, or its address taken.
fn written(name: &str, lines: &[SourceLine], edits: &[Vec<LineEdit>]) -> bool {
    lines.iter().zip(edits).any(|(line, edits)| {
        let text = shown(line, edits).text;
        globals::places_of(&text, name).any(|at| {
            let before = text[..at].trim_end();
            let after = text[at + name.len()..].trim_start();
            let assigned = after.starts_with('=') && !after.starts_with("==")
                || [
                    "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", "++", "--",
                ]
                .iter()
                .any(|operator| after.starts_with(operator));
            let member = after.starts_with(['.', '[']) || after.starts_with("->");
            assigned
                || before.ends_with("++")
                || before.ends_with("--")
                || before.ends_with('&') && !before.ends_with("&&") && !member
        })
    })
}
