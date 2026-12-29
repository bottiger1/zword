//! Calls of virtual functions, by the tables the classes declare.
//!
//! `(**(uint64_t*)(*(uint64_t*)v5 + 0x10))(v5)` calls what the third entry of
//! the table points to that `*v5` begins with. Which function runs depends on
//! the object, so the call reads `v5->__vftable->name(v5)`, by the member
//! function that has the entry in the class `v5` points to.

use std::rc::Rc;

use super::bases::is_base;
use super::{Context, LineEdit, PathStep, fields, members, own};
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
}

impl Context<'_> {
    /// The classes at the start of `ty`, itself first, down to the one that
    /// brings the table there, or None where the types show none.
    fn table_at_start(&self, ty: &Ty, left: &mut usize) -> Option<Vec<Rc<TypeDef>>> {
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
                .iter()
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
                (None, function) => named = function.cloned(),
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
            .flat_map(|class| {
                (class.virtuals.iter())
                    .filter(|function| function.name == name)
                    .map(|function| function.signature.clone())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// The object in a `def` that begins at `offset` with the address of its
    /// class's virtual table, and its type; no path and no type for the `def`
    /// itself. Without the bases that begin where the object does, whose
    /// table it is too.
    fn object_with_table(&self, def: &TypeDef, offset: u64) -> Option<(Vec<PathStep>, Option<Ty>)> {
        let mut class = Rc::new(def.clone());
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
                && let object = shown
                    .split(&format!("->{TABLE}"))
                    .next()
                    .unwrap_or("")
                    .to_owned()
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
                if !function.function.name.starts_with('~') {
                    self.register_call(text, end, &signature);
                }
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
                    self.noted_arguments(text, end, &signature, edits);
                    self.fewer_arguments(text, end, &signature, true, edits);
                    self.zero_arguments(text, end, &signature, edits);
                }
                self.virtual_bytes(text, end, &object, &signature, edits);
            }
        }
    }

    /// Whether an object of `ty` begins with the address of a table.
    pub(super) fn starts_with_table(&self, ty: &Ty) -> bool {
        self.table_at_start(ty, &mut { MAX_CLASSES }).is_some()
    }

    /// Where the callee that opens at `open` of `text` ends, and the
    /// prototype of the virtual function it is.
    pub(super) fn virtual_signature(
        &mut self,
        text: &str,
        open: usize,
    ) -> Option<(usize, Signature)> {
        let (end, _, entry) = self.virtual_call(text, open)?;
        let function = entry?.function;
        if function.name.starts_with('~') {
            return None;
        }
        let mut signature = function.signature;
        // A PDB has no name for the object.
        if let Some((name, _)) = signature.params.first_mut() {
            *name = "this".to_owned();
        }
        Some((end, signature))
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
        let Entry { offset, function } = function;
        if function.name.starts_with('~') {
            return None;
        }
        let callee = (flow::Called::Entry(offset), function.name.as_str(), sites);
        self.pointed_arguments(text, after, callee, &function.signature)
    }

    /// Whether the arguments at `spans` of a virtual call in `text` have a number
    /// where the prototype `signature` of the slot has an integer, or the other
    /// way round: that speaks against the slot being that function's.
    fn speaks_against(&self, text: &str, spans: &[(usize, usize)], signature: &Signature) -> bool {
        self.abi.name == "win64"
            && (spans.iter().zip(&signature.params)).any(|(&(from, to), (_, ty))| {
                super::calls::in_number_register(text[from..to].trim_start())
                    != self.number(ty).is_some()
            })
    }

    /// [`Self::hidden_return`] for the virtual function of `object` called at
    /// `after` of `text`, where its prototype does not say it. Microsoft x64
    /// returns every class from a member in memory, its address after the
    /// object; System V lists the address first, where there is one.
    pub(super) fn virtual_result(
        &self,
        text: &str,
        after: usize,
        object: &str,
        signature: &Signature,
    ) -> Result<Option<usize>, ()> {
        if self.abi.name == "win64" {
            return match signature.ret.as_ref().map(|ty| self.strip(ty)) {
                Some(Ty::Named {
                    kind: DefKind::Struct | DefKind::Union,
                    name,
                }) if !name.starts_with("__m")
                    && signature.calling_convention.as_deref() != Some("vectorcall") =>
                {
                    Ok(Some(1))
                }
                _ => Err(()),
            };
        }
        let spans = super::call_arguments(text, after).unwrap_or_default();
        let place =
            (spans.iter()).position(|&(from, to)| self.display(text[from..to].trim()) == object);
        match place {
            Some(0) => Ok(None),
            Some(1) => Ok(Some(0)),
            _ => Err(()),
        }
    }

    /// Passes what the list of a virtual call has for a `bool` parameter of the
    /// prototype `signature` of the slot as the byte the callee reads, as at a
    /// direct call ([`Self::bool_arguments`]).
    fn virtual_bytes(
        &self,
        text: &str,
        after: usize,
        object: &str,
        signature: &Signature,
        edits: &mut Vec<LineEdit>,
    ) {
        let spans = super::call_arguments(text, after).unwrap_or_default();
        if self.hidden_return(signature) == Ok(None) && self.speaks_against(text, &spans, signature)
        {
            return;
        }
        let (mut bytes, mut cut) = (Vec::new(), Vec::new());
        self.bool_arguments(
            text,
            after,
            (None, Some(object)),
            signature,
            &mut bytes,
            &mut cut,
        );
        self.insert_conversions(bytes, edits);
        own::replace_all(edits, text, cut);
    }

    /// Moves what the note of a virtual call names as only possible into its
    /// list, where the prototype `signature` of the slot has a parameter in
    /// that register ([`Self::possible_arguments`]).
    fn noted_arguments(
        &self,
        text: &str,
        after: usize,
        signature: &Signature,
        edits: &mut Vec<LineEdit>,
    ) {
        if signature.variadic || self.hidden_return(signature) != Ok(None) {
            return;
        }
        let Some((mut spans, close)) = super::argument_list(text, after) else {
            return;
        };
        if spans.len() == 1 && text[spans[0].0..spans[0].1].trim().is_empty() {
            spans.clear();
        }
        // A number this function received is `float` in its header only where
        // each use of the register is read as one, and this is none of those.
        let received = |&(from, to): &(usize, usize)| {
            let entry = &text[from..to];
            (entry.split_once('=').map_or(entry, |(_, value)| value)).starts_with("xmm")
        };
        if self.speaks_against(text, &spans, signature)
            || super::calls::note_entries(text, after).iter().any(received)
        {
            return;
        }
        let numbers = (spans.iter())
            .filter(|&&(from, to)| super::calls::in_number_register(text[from..to].trim_start()))
            .count();
        let passed = self.possible_arguments(text, after, (&spans, close), numbers, signature);
        let new: Vec<LineEdit> = passed.into_iter().flat_map(|entry| entry.edits).collect();
        if (new.iter()).all(|edit| self.whole(edit.start, edit.end, edits)) {
            edits.extend(new);
        }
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
            let entry = self
                .entry_at(&pointer, offset)
                .map(|function| Entry { offset, function });
            return Some((close + 1, format!("{path}.{TABLE}->{function}"), entry));
        }
        let function = self.entry_name(&ty, offset)?;
        let entry = self
            .entry_at(&ty, offset)
            .map(|function| Entry { offset, function });
        self.note_type(&ty);
        Some((close + 1, format!("{object}->{TABLE}->{function}"), entry))
    }
}
