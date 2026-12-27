//! Calls of virtual functions, by the tables the classes declare.
//!
//! `(**(uint64_t*)(*(uint64_t*)v5 + 0x10))(v5)` calls what the third entry of
//! the table points to that `*v5` begins with. Which function runs depends on
//! the object, so the call reads `v5->__vftable->name(v5)`, by the member
//! function that has the entry in the class `v5` points to.

use std::collections::HashMap;

use super::bases::is_base;
use super::references::Shown;
use super::{Context, LineEdit, PathStep, fields, globals, members, own};
use crate::annotations::inferred_names::{group, identifiers};
use crate::decompile::SourceLine;
use crate::types::flow;
use crate::types::layout;
use crate::types::model::{DefKind, Signature, Ty, TypeDef, Virtual};

/// The most classes looked at for one table.
const MAX_CLASSES: usize = 64;

/// What the text calls the address of its class's table in an object.
pub(super) const TABLE: &str = "__vftable";

/// The function whose address is `offset` bytes into the table a call goes
/// through.
struct Entry {
    offset: i64,
    function: Virtual,
    /// What the other functions of its name take that the call may be of too;
    /// None where that is not known.
    others: Option<Vec<Signature>>,
}

/// The calls of virtual functions by the stored line: where the callee opens,
/// and what it and the others of its name take. None for a call that is one
/// of two functions.
pub(super) type Overloaded = HashMap<String, Vec<(usize, Option<Called>)>>;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Called {
    pub(super) name: String,
    pub(super) signature: Signature,
    /// [`Entry::others`].
    pub(super) others: Option<Vec<Signature>>,
}

impl Called {
    /// Where the arguments of the call open that is at `open` of the stored
    /// `line`, in the text `now` shows of it.
    pub(super) fn shown_at(
        &self,
        now: &Shown,
        open: usize,
        line: &SourceLine,
        edits: &[LineEdit],
    ) -> Option<usize> {
        let from = now.start(open, line, edits)?;
        let called = format!("->{}(", self.name);
        let found = now.text[from..].find(&called)?;
        Some(from + found + called.len() - 1)
    }
}

/// Names the object a virtual function of `signature` is called of.
fn of_object(signature: &mut Signature) {
    if let Some((name, _)) = signature.params.first_mut() {
        "this".clone_into(name);
    }
}

impl Context<'_> {
    /// The classes at the start of `ty`, itself first, down to the one that
    /// brings the table there, or None where the types show none.
    fn table_at_start(&self, ty: &Ty, left: &mut usize) -> Option<Vec<TypeDef>> {
        *left = left.checked_sub(1)?;
        let def = self
            .aggregate(ty)
            .filter(|def| def.kind == DefKind::Struct)?;
        if def.virtual_table {
            return Some(vec![def]);
        }
        let mut classes = def
            .fields
            .iter()
            .filter(|field| field.offset == 0 && field.name.starts_with("__base_"))
            .find_map(|base| self.table_at_start(&base.ty, left))?;
        classes.insert(0, def);
        Some(classes)
    }

    /// The virtual function whose entry is at `offset` of the table an
    /// object of `pointer` begins with, as the most derived class that
    /// declares it does. A destructor has no prototype a call follows: the
    /// compiler passes it what the source does not say.
    pub(super) fn virtual_at(&self, pointer: &Ty, offset: i64) -> Option<Virtual> {
        self.entry_at(pointer, offset)
            .filter(|function| !function.name.starts_with('~'))
    }

    /// The name of the function the entry calls. The entry of a destructor
    /// has no function of the source: cl puts there one that takes a flag,
    /// destroys the object or an array of them and frees the memory, which
    /// its debug information calls `__vecDelDtor`.
    fn entry_name(&self, pointer: &Ty, offset: i64) -> Option<String> {
        let function = self.entry_at(pointer, offset)?;
        if !function.name.starts_with('~') {
            return Some(function.name);
        }
        let Ty::Pointer { to, .. } = self.strip(pointer) else {
            return None;
        };
        let classes = self.table_at_start(&to, &mut { MAX_CLASSES })?;
        // GCC has two entries for it, and its member for the table.
        let gcc = classes
            .last()?
            .fields
            .iter()
            .any(|field| field.name.starts_with("_vptr"));
        (layout::is_windows(&self.abi) && !gcc).then(|| "__vecDelDtor".to_owned())
    }

    pub(super) fn entry_at(&self, pointer: &Ty, offset: i64) -> Option<Virtual> {
        let offset = u64::try_from(offset).ok()?;
        let Ty::Pointer { to, .. } = self.strip(pointer) else {
            return None;
        };
        // The class and its bases may all declare it. Where they give the
        // entry different names, one of them is of another table.
        let mut named: Option<Virtual> = None;
        for class in self.table_at_start(&to, &mut { MAX_CLASSES })? {
            let mut here = class
                .virtuals
                .into_iter()
                .filter(|function| function.offset == offset);
            let (function, more) = (here.next(), here.next());
            match (&named, function) {
                _ if more.is_some() => return None,
                (Some(known), Some(function))
                    if known.name != function.name
                        // Each class names its destructor after itself.
                        && !(known.name.starts_with('~') && function.name.starts_with('~')) =>
                {
                    return None;
                }
                (None, function) => named = function,
                _ => {}
            }
        }
        named
    }

    /// What the virtual functions called `name` of the table an object of
    /// the class `ty` begins with return.
    pub(super) fn virtual_results(&self, ty: &Ty, name: &str) -> Vec<Ty> {
        let named = self.virtuals_named(ty, name);
        named.iter().map(Signature::ret).collect()
    }

    /// The prototypes of the virtual functions called `name` of the table an
    /// object of the class `ty` begins with.
    pub(super) fn virtuals_named(&self, ty: &Ty, name: &str) -> Vec<Signature> {
        (self.table_at_start(ty, &mut { MAX_CLASSES }))
            .into_iter()
            .flatten()
            .flat_map(|class| class.virtuals)
            .filter(|function| function.name == name)
            .map(|function| function.signature)
            .collect()
    }

    /// The object in a `def` that begins at `offset` with the address of its
    /// class's virtual table, and its type; no path and no type for the `def`
    /// itself. Without the bases that begin where the object does, whose
    /// table it is too.
    fn object_with_table(&self, def: &TypeDef, offset: u64) -> Option<(Vec<PathStep>, Option<Ty>)> {
        let mut class = def.clone();
        let mut offset = offset;
        let mut path: Vec<PathStep> = Vec::new();
        // The steps up to the last that leads past the start of a class.
        let mut kept = 0;
        let mut object = None;
        for _ in 0..MAX_CLASSES {
            if class.kind != DefKind::Struct {
                return None;
            }
            if class.virtual_table && offset == 0 {
                path.truncate(kept);
                return Some((self.without_bases(def, path), object));
            }
            // One member there, no bytes of two.
            let mut there = class.fields.iter().filter(|field| {
                field.bits.is_none()
                    && field.offset <= offset
                    && self
                        .size_of(&field.ty)
                        .is_some_and(|size| offset - field.offset < size)
            });
            let (Some(field), None) = (there.next(), there.next()) else {
                return None;
            };
            if !field.name.is_empty() {
                path.push(PathStep::Field(field.name.clone()));
            }
            if field.offset != 0 || !is_base(&field.name) {
                kept = path.len();
                object = Some(field.ty.clone());
            }
            offset -= field.offset;
            let next = self.aggregate(&field.ty)?;
            class = next;
        }
        None
    }

    /// The address of a virtual table at `offset` of `def`. A PDB lists the
    /// table and no member for it.
    pub(super) fn table_member(
        &self,
        def: &TypeDef,
        offset: u64,
        size: u64,
    ) -> Option<(Vec<PathStep>, Ty)> {
        if size != u64::from(self.abi.pointer_size) {
            return None;
        }
        let (mut path, _) = self.object_with_table(def, offset)?;
        path.push(PathStep::Field(TABLE.to_owned()));
        // Addresses of functions: a sum with it is one in bytes only as an
        // integer.
        let pointer = |to| Ty::Pointer {
            to: Box::new(to),
            size: self.abi.pointer_size,
            reference: false,
        };
        Some((path, pointer(pointer(Ty::Void))))
    }

    /// Names the virtual functions `text` calls.
    pub(super) fn virtual_calls(&mut self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        if self.planning {
            return;
        }
        let text = line.text.as_str();
        let sites = members::sites(line);
        for (open, _) in text.match_indices("(*") {
            if let Some((end, shown, function)) = self.virtual_call(text, open)
                && self.whole(open, end, edits)
                && own::replace(edits, text, open, end, shown, "field")
                && let Some(function) = function
                && {
                    self.computed_pointer(text, (open, end), &function.function.signature, edits);
                    self.declared_arguments(text, end, &function.function.signature, edits);
                    true
                }
            {
                let signature = function.function.signature.clone();
                self.note_overloaded(text, open, &function);
                let says = self.bool_result(&signature);
                let known = (self.virtual_bools)
                    .entry(crate::ident::display(&function.function.name).into_owned())
                    .or_insert(says);
                *known &= says;
                if let Some((start, stop, list)) =
                    self.virtual_arguments(text, end, &sites, function)
                    && self.whole(start, stop, edits)
                {
                    own::replace(edits, text, start, stop, list, "argument");
                } else {
                    self.fewer_arguments(text, end, &signature, true, edits);
                    self.zero_arguments(text, end, &signature, edits);
                }
            }
        }
    }

    fn entry(&self, pointer: &Ty, offset: i64) -> Option<Entry> {
        let function = self.entry_at(pointer, offset)?;
        let Ty::Pointer { to, .. } = self.strip(pointer) else {
            return None;
        };
        let others = self.other_virtuals(&to, &function);
        Some(Entry {
            offset,
            function,
            others,
        })
    }

    /// What the other functions of the name of `function` take that a call of
    /// it by an object of the class `to` may be of; None where that is not
    /// known. The table has the virtual ones; the class may have more.
    fn other_virtuals(&self, to: &Ty, function: &Virtual) -> Option<Vec<Signature>> {
        let mut others = self.virtuals_named(to, &function.name);
        others.iter_mut().for_each(of_object);
        let mut classes: Vec<String> = Vec::new();
        for signature in others.iter().chain([&function.signature]) {
            let (_, this) = signature.params.first()?;
            let Ty::Pointer { to, .. } = self.strip(this) else {
                return None;
            };
            let Ty::Named { name, .. } = self.strip(&to) else {
                return None;
            };
            if !classes.contains(&name) {
                classes.push(name);
            }
        }
        for class in classes {
            let name = format!("{class}::{}", function.name);
            for address in globals::all_named(self.set, &name) {
                others.push(self.callee_signature(address)?);
            }
        }
        // An override differs in `this` only.
        let mut taken = function.signature.clone();
        of_object(&mut taken);
        let own = |signature: &Signature| Signature {
            params: signature.params[1..].to_vec(),
            ..signature.clone()
        };
        let member = |signature: &Signature| {
            (signature.params.first()).is_some_and(|(name, _)| name == "this")
        };
        let same = |other: &Signature| {
            member(other)
                && self.takes_alike(&own(&taken), &own(other))
                && self.of_constant(&taken) == self.of_constant(other)
        };
        others.retain(|other| !same(other));
        self.may_take(&taken, &mut others);
        Some(others)
    }

    /// Whether the object a member function is called of is `const`.
    fn of_constant(&self, signature: &Signature) -> Option<(bool, bool)> {
        match self.strip(&signature.params.first()?.1) {
            Ty::Pointer { to, .. } => self.qualifiers(&to),
            _ => None,
        }
    }

    /// Keeps which of several functions of a name the call at `open` of
    /// `text` is of ([`Overloaded`]).
    fn note_overloaded(&mut self, text: &str, open: usize, entry: &Entry) {
        let mut signature = entry.function.signature.clone();
        of_object(&mut signature);
        let called = Called {
            name: crate::ident::display(&entry.function.name).into_owned(),
            signature,
            others: entry.others.clone(),
        };
        let calls = (self.overloaded_entries)
            .entry(text.to_owned())
            .or_default();
        match calls.iter_mut().find(|(at, _)| *at == open) {
            Some((_, known)) => {
                if known.as_ref() != Some(&called) {
                    *known = None;
                }
            }
            None => calls.push((open, Some(called))),
        }
    }

    /// What of the arguments of the virtual call of `function`, whose callee
    /// ends at `after` in `text`, reads as its prototype says in the
    /// readable view: the parameters the function hands on as it received
    /// them, for a list that is only `?`, and a note
    /// ([`super::BEYOND`]) on the registers past them, which nothing was
    /// written to for the call.
    fn virtual_arguments(
        &self,
        text: &str,
        after: usize,
        sites: &[u64],
        function: Entry,
    ) -> Option<(usize, usize, String)> {
        let Entry {
            offset, function, ..
        } = function;
        if function.name.starts_with('~') {
            return None;
        }
        let callee = (flow::Called::Entry(offset), function.name.as_str(), sites);
        self.pointed_arguments(text, after, callee, &function.signature)
    }

    /// The variable `loaded` of `text` begins with, and the offsets of the
    /// pointer-wide loads through it, the last of which gives the whole.
    pub(super) fn loads(
        &self,
        text: &str,
        loaded: std::ops::Range<usize>,
    ) -> Option<(String, Vec<i64>)> {
        let mut variables = identifiers(text)
            .into_iter()
            .filter(|name| loaded.contains(&name.start))
            .filter(|name| {
                let name = &text[name.clone()];
                self.vars.contains_key(name) || self.tables.contains_key(name)
            });
        let (Some(base), None) = (variables.next(), variables.next()) else {
            return None;
        };
        let name = &text[base.clone()];
        let declared = match self.decls.get(name) {
            Some(decl) => decl.declared.clone()?,
            None => fields::Declared::Integer("uint64_t".into()),
        };
        let pointer_bytes = u64::from(self.abi.pointer_size);
        let found = fields::occurrence(text, base.start, base.len(), &declared, &self.structs);
        let fields::Use::Access {
            access,
            address: false,
        } = found.shown
        else {
            return None;
        };
        if fields::spelling_bytes(&access.spelling) != Some(pointer_bytes)
            || access.spelling.contains(['*', 'd'])
        {
            return None;
        }
        let mut offsets =
            flow::loaded_through(text, &loaded, found.start..found.end, pointer_bytes)?;
        offsets.insert(0, access.offset);
        Some((name.to_owned(), offsets))
    }

    /// Where the callee that opens at `open` ends, and how it reads.
    fn virtual_call(&mut self, text: &str, open: usize) -> Option<(usize, String, Option<Entry>)> {
        let (close, parts) = group(text, open, b',')?;
        let [whole] = &parts[..] else {
            return None;
        };
        if !text[close + 1..].starts_with('(') {
            return None;
        }
        let pointer_bytes = u64::from(self.abi.pointer_size);
        let (name, mut offsets) = self.loads(text, whole.start + 1..whole.end)?;
        let offset = offsets.pop()?;
        // Through a variable that holds the table, the object that is passed.
        let mut name = name.as_str();
        // Where the object of the table is in what is pointed to.
        let mut within = 0;
        let held = match offsets.pop() {
            Some(at) => {
                within = at;
                None
            }
            None => Some(self.tables.get(name)?.clone()),
        };
        if let Some(object) = &held {
            let flow::Write::Copy(object) = object else {
                return None;
            };
            let rest = &text[close + 2..];
            let passed = rest.strip_prefix(object.as_str())?;
            // `v1 /* rdx=v2? */`: a register that may pass more.
            if !passed.starts_with([',', ')']) && !passed.starts_with(" /* ") {
                return None;
            }
            // Neither has another value since the table was read, and nothing
            // can have written the object: hooks replace its table.
            let line = (text, self.source);
            if !self.ranges.holds(line, open, name, object) {
                return None;
            }
            name = object;
        }
        // From the variable to the object, by the members loaded.
        let mut ty = self.vars.get(name)?.ty.clone();
        let mut object = self.typed_base(name, Some(&ty));
        for offset in offsets {
            let Ty::Pointer { to, .. } = self.strip(&ty) else {
                return None;
            };
            let (member, path) = self.member_type(&to, offset, pointer_bytes)?;
            let arrow = if path.starts_with('[') { "" } else { "->" };
            object = format!("{object}{arrow}{path}");
            ty = member;
        }
        if within != 0
            && let Ty::Pointer { to, .. } = self.strip(&ty)
        {
            let def = self.aggregate(&to)?;
            let (path, inner) = self.object_with_table(&def, u64::try_from(within).ok()?)?;
            let path = super::path_text(&object, &path, true);
            self.note_type(&ty);
            let pointer = Ty::Pointer {
                to: Box::new(inner?),
                size: self.abi.pointer_size,
                reference: false,
            };
            let function = self.entry_name(&pointer, offset)?;
            let entry = self.entry(&pointer, offset);
            return Some((close + 1, format!("{path}.{TABLE}->{function}"), entry));
        }
        let function = self.entry_name(&ty, offset)?;
        let entry = self.entry(&ty, offset);
        self.note_type(&ty);
        Some((close + 1, format!("{object}->{TABLE}->{function}"), entry))
    }
}
