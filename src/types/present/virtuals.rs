//! Calls of virtual functions, by the tables the classes declare.
//!
//! `(**(uint64_t*)(*(uint64_t*)v5 + 0x10))(v5)` calls what the third entry of
//! the table points to that `*v5` begins with. Which function runs depends on
//! the object, so the call reads `v5->__vftable->name(v5)`, by the member
//! function that has the entry in the class `v5` points to.

use super::bases::is_base;
use super::{
    Context, LineEdit, PathStep, call_arguments, fields, integer_class, own, pure_argument,
};
use crate::annotations::inferred_names::{group, identifiers};
use crate::types::flow;
use crate::types::layout;
use crate::types::model::{DefKind, Ty, TypeDef, Virtual};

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

/// How many arguments the convention of `abi` passes in registers.
fn registers_passed(abi: &crate::types::model::Abi) -> usize {
    crate::types::store::argument_registers(abi).len()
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
    pub(super) fn virtual_calls(&mut self, text: &str, edits: &mut Vec<LineEdit>) {
        if self.planning {
            return;
        }
        for (open, _) in text.match_indices("(*") {
            if let Some((end, shown, function)) = self.virtual_call(text, open)
                && self.whole(open, end, edits)
                && own::replace(edits, text, open, end, shown, "field")
                && let Some(function) = function
                && let Some((start, stop, list)) = self.virtual_arguments(text, end, function)
                && self.whole(start, stop, edits)
            {
                own::replace(edits, text, start, stop, list, "argument");
            }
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
        function: Entry,
    ) -> Option<(usize, usize, String)> {
        let Entry { offset, function } = function;
        let signature = &function.signature;
        let count = signature.params.len();
        // An object returned in memory has an argument the prototype does
        // not list.
        if count == 0
            || function.name.starts_with('~')
            || signature.variadic
            || self.hidden_return(signature) != Ok(None)
        {
            return None;
        }
        let callee = flow::Called::Entry(offset);
        let note = self.past(text, &[], (callee, &function.name), after, signature);
        let spans = call_arguments(text, after)?;
        let close = super::argument_list(text, after)?.1;
        if let [(from, to)] = spans[..]
            && text[from..to].trim() == "?"
        {
            // `?` for a parameter on the stack too.
            let registers = crate::types::store::argument_registers(&self.abi).get(..count)?;
            let given = signature.params.iter().zip(registers);
            let mut list = Vec::new();
            for ((_, ty), &register) in given {
                let own = self.vars.get(register).filter(|_| {
                    !self.written.contains(register)
                        && integer_class(ty, &self.abi, &self.resolvers, 0)
                })?;
                // A narrower type of its own says nothing of the bytes the
                // callee may read above it.
                if !integer_class(&own.ty, &self.abi, &self.resolvers, 0)
                    || self.size_of(&own.ty)? < self.size_of(ty)?
                {
                    return None;
                }
                list.push(self.display(register));
            }
            if !self.neighbours?.handed_on(self.entry, callee, count) {
                return None;
            }
            let rest = match note {
                Some(note) => note,
                None if count == registers_passed(&self.abi) => String::new(),
                None => ", ?".to_owned(),
            };
            return Some((from, close, format!("{}{rest}", list.join(", "))));
        }
        let note = note?;
        let &(_, end) = spans.get(count - 1)?;
        let listed = |&(from, to): &(usize, usize)| {
            let argument = text[from..to].trim();
            !argument.is_empty() && argument != "?"
        };
        let extra = spans[count..].iter().filter(|span| listed(span));
        (spans[..count].iter().all(listed)
            && extra
                .clone()
                .all(|&(from, to)| pure_argument(&text[from..to])))
        .then_some((end, close, note))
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
        let loaded = whole.start + 1..whole.end;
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
        let offset = offsets.pop()?;
        // Through a variable that holds the table, the object that is passed.
        let mut name = name;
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
            if !passed.starts_with([',', ')']) {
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
