//! Which addresses of virtual tables the constructors and destructors of an
//! x86-64 ELF image store in their objects.
//!
//! An address point of a virtual table may also be a number a program made of
//! another object's address (see [`super::source_pointers`]). It is the
//! table's where all of this holds:
//!
//! - The function is a constructor or destructor by its symbol, or a thunk of
//!   one, and stores the address where an object of its class has a pointer to
//!   a virtual table: as far from its start as the class's own tables say.
//! - The table is of that class or of one of its bases, by the type
//!   information it carries. A table made for the construction of a base
//!   carries that base's.
//! - The program can have written nothing else there. Before the bases are
//!   made the storage is the program's: a constructor proves only the table of
//!   its own class, which it must store, and that only where it takes the
//!   address once and calls no other constructor of the class. A deleting
//!   destructor ends with the `operator delete` of the class, which may write
//!   to what was the object: what it stores is proven only where the
//!   destructor itself, which it holds a copy of, takes the address as often.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
};

use super::{
    features::mapped_bytes,
    source_pointers::{Callee, Code, Kind, special_member},
};
use crate::{
    function_index::{FunctionIndex, NameKind},
    image::{Image, NamedSlot},
};

/// The type information of a class.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Type {
    At(u64),
    /// Another image's, or one of several of the name.
    Named(String),
}

/// What is asked of the image.
pub(super) struct Source<'a> {
    pub image: &'a Image,
    pub index: &'a FunctionIndex,
    /// The slots bound by name.
    pub named: &'a HashMap<u64, NamedSlot>,
    /// The address a slot with these bytes holds.
    pub pointer: &'a dyn Fn(u64, &[u8]) -> Option<u64>,
    pub is_address_point: &'a dyn Fn(u64) -> bool,
    /// See [`Code::new`].
    pub is_function: &'a dyn Fn(u64) -> bool,
}

impl Source<'_> {
    fn word(&self, slot: u64) -> Option<[u8; 8]> {
        let bytes = mapped_bytes(self.image, slot, slot.checked_add(8)?);
        bytes.try_into().ok()
    }

    fn half(&self, slot: u64) -> Option<u32> {
        let bytes = mapped_bytes(self.image, slot, slot.checked_add(4)?);
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    }
}

/// A class with virtual functions.
#[derive(Debug, PartialEq, Eq)]
struct Class {
    /// Where its object has pointers to virtual tables.
    places: Vec<i64>,
    /// Its own type and those of its bases, as far as the image has them.
    types: HashSet<Type>,
    own: Type,
    /// Also where the image does not say.
    has_virtual_bases: bool,
}

/// A constructor or destructor.
#[derive(Clone, PartialEq, Eq)]
struct Special {
    kind: Kind,
    /// Where in the object its first argument points.
    at: i64,
    /// The name of its class's tables.
    table: String,
    class: Rc<Class>,
}

pub(super) struct ClassTables<'a> {
    source: Source<'a>,
    /// The type information the image names once.
    types: HashMap<&'a str, Option<u64>>,
    functions: HashMap<u64, Special>,
    /// What a call to an address may construct or destroy.
    callees: HashMap<u64, Vec<(Kind, Rc<Class>)>>,
    /// The ends of constructors the compiler made functions of their own.
    parts: HashSet<u64>,
    /// The destructor of a whole object, by the name of the class's tables.
    destructors: HashMap<String, u64>,
}

impl<'a> ClassTables<'a> {
    /// `groups` are the extents of the image's groups of virtual tables.
    pub fn new(source: Source<'a>, groups: &[(u64, u64)]) -> Self {
        let mut this = Self {
            source,
            types: HashMap::new(),
            functions: HashMap::new(),
            callees: HashMap::new(),
            parts: HashSet::new(),
            destructors: HashMap::new(),
        };
        if groups.is_empty() {
            return this;
        }
        let index = this.source.index;
        let names = || {
            (0..index.name_count())
                .map(|ordinal| index.name(ordinal))
                .filter(|name| name.inferred_from.is_none())
        };
        // The runtime's classes of type information, by address.
        let mut kinds: BTreeMap<u64, &str> = BTreeMap::new();
        for name in names().filter(|name| name.kind == NameKind::Data) {
            if name.name.starts_with("_ZTI") {
                this.types
                    .entry(name.name)
                    .and_modify(|known| {
                        if *known != Some(name.address) {
                            *known = None;
                        }
                    })
                    .or_insert(Some(name.address));
            } else if name.name.starts_with("_ZTVN10__cxxabiv1") {
                kinds.insert(name.address, name.name);
            }
        }
        // `None` where two groups have the name and their classes differ
        // (each source file may have one of its own).
        let mut classes: HashMap<&str, Option<Rc<Class>>> = HashMap::new();
        for name in names() {
            if name.kind != NameKind::Data || !name.name.starts_with("_ZTV") {
                continue;
            }
            let Ok(at) = groups.binary_search_by_key(&name.address, |group| group.0) else {
                continue;
            };
            let class = this.class(groups[at], &kinds).map(Rc::new);
            classes
                .entry(name.name)
                .and_modify(|known| {
                    if *known != class {
                        *known = None;
                    }
                })
                .or_insert(class);
        }
        let mut functions: HashMap<u64, Option<Special>> = HashMap::new();
        for name in names() {
            let is_stub = name.kind == NameKind::ImportThunk;
            if name.kind != NameKind::Function && !is_stub {
                continue;
            }
            let special = special_member(name.name).and_then(|(at, members)| {
                members.into_iter().find_map(|(kind, tables)| {
                    let table = tables
                        .into_iter()
                        .find(|table| classes.contains_key(&**table))?;
                    let class = classes[&*table].clone()?;
                    Some(Special {
                        kind,
                        at,
                        table,
                        class,
                    })
                })
            });
            if let Some(special) = &special
                && is_constructor(special.kind)
                && name.name.contains(".part.")
            {
                this.parts.insert(name.address);
            } else if let Some(special) = &special {
                let callees = this.callees.entry(name.address).or_default();
                callees.push((special.kind, special.class.clone()));
            }
            if is_stub {
                continue;
            }
            // Two source files may each have a class of one name, only one of
            // them with virtual functions, where the name is the file's own.
            // And a constructor of a class with virtual bases, where it makes
            // a base of an object, is given the tables by its caller.
            let mut special = special.filter(|special| {
                !(is_of_one_file(name.name)
                    || special.kind == Kind::BaseConstructor && special.class.has_virtual_bases)
            });
            if let Some(special) = &mut special
                && special.kind == Kind::BaseConstructor
            {
                special.kind = Kind::Constructor;
            }
            if let Some(special) = &special
                && special.kind == Kind::Destructor
                && special.at == 0
            {
                // That of a whole object, if the image has it.
                let known = this.destructors.entry(special.table.clone());
                let known = known.or_insert(name.address);
                if name.name.contains("D1E") {
                    *known = name.address;
                }
            }
            // Every name of the code there is of such a function.
            functions
                .entry(name.address)
                .and_modify(|known| {
                    if *known != special {
                        *known = None;
                    }
                })
                .or_insert(special);
        }
        this.functions = functions
            .into_iter()
            .filter_map(|(address, special)| Some((address, special?)))
            .collect();
        this
    }

    /// The class of a group of virtual tables.
    fn class(&self, group: (u64, u64), kinds: &BTreeMap<u64, &str>) -> Option<Class> {
        let mut places = Vec::new();
        let mut own = None;
        for point in (group.0..group.1)
            .step_by(8)
            .filter(|slot| (self.source.is_address_point)(*slot))
        {
            // The zeros before a table for virtual bases look like one of a
            // class without type information.
            let Some(of) = self.type_at(point - 8) else {
                continue;
            };
            places.push(-i64::from_le_bytes(self.source.word(point - 16)?));
            // All of one class.
            if own.get_or_insert_with(|| of.clone()) != &of {
                return None;
            }
        }
        places.sort_unstable();
        let own = own?;
        let mut types = HashSet::from([own.clone()]);
        let mut open = vec![own.clone()];
        let mut has_virtual_bases = false;
        while let Some(one) = open.pop() {
            let bases = self.bases(&one, kinds);
            has_virtual_bases |= bases.as_ref().is_none_or(|bases| bases.1);
            for base in bases.unwrap_or_default().0 {
                if types.insert(base.clone()) {
                    open.push(base);
                }
            }
        }
        Some(Class {
            places,
            types,
            own,
            has_virtual_bases,
        })
    }

    /// The type information a slot names.
    fn type_at(&self, slot: u64) -> Option<Type> {
        let Some(symbol) = self.source.named.get(&slot) else {
            return (self.source.pointer)(slot, &self.source.word(slot)?).map(Type::At);
        };
        if !symbol.name.starts_with("_ZTI") || symbol.addend != 0 {
            return None;
        }
        Some(match self.types.get(symbol.name.as_str()) {
            Some(Some(address)) => Type::At(*address),
            _ => Type::Named(symbol.name.clone()),
        })
    }

    /// The direct bases type information of the image's own names, and
    /// whether one is virtual. `None` where it does not say.
    fn bases(&self, of: &Type, kinds: &BTreeMap<u64, &str>) -> Option<(Vec<Type>, bool)> {
        const MAX_BASES: u32 = 1024;
        let Type::At(at) = *of else {
            return None;
        };
        // Its first word leads behind the two that start the table of its
        // own class.
        let kind = match self.source.named.get(&at) {
            Some(symbol) if symbol.addend == 16 => symbol.name.as_str(),
            Some(_) => return None,
            None => {
                let table = (self.source.pointer)(at, &self.source.word(at)?)?;
                kinds.get(&table.checked_sub(16)?)?
            }
        };
        match kind.strip_prefix("_ZTVN10__cxxabiv1")? {
            "20__si_class_type_infoE" => Some((vec![self.type_at(at.checked_add(16)?)?], false)),
            "21__vmi_class_type_infoE" => {
                let count = self.source.half(at.checked_add(20)?)?;
                let first = at.checked_add(24)?;
                if count > MAX_BASES {
                    return None;
                }
                let mut bases = (Vec::new(), false);
                for base in (0..u64::from(count)).map(|base| first + 16 * base) {
                    bases.0.push(self.type_at(base)?);
                    bases.1 |= self.source.half(base + 8)? & 1 != 0;
                }
                Some(bases)
            }
            "17__class_type_infoE" => Some((Vec::new(), false)),
            _ => None,
        }
    }

    /// Whether the function at `start` is one whose stores say something.
    pub fn is_special(&self, start: u64) -> bool {
        self.functions.contains_key(&start)
    }

    /// Of the instructions of the function at `start` that take the address
    /// point of a virtual table, by address: those that take the table's.
    pub fn proven(&self, start: u64, code: &Code<'_>, takes: &[(u64, usize)]) -> Vec<usize> {
        let Some(special) = self.functions.get(&start) else {
            return Vec::new();
        };
        let class = &special.class;
        let set = |code: &Code<'_>, at: i64, takes: &[(u64, usize)]| {
            let mut taken: Vec<usize> = takes.iter().map(|take| take.1).collect();
            taken.sort_unstable();
            code.tables_set(&taken, at, &class.places)
        };
        let own = set(code, special.at, takes);
        if own.is_empty() {
            return own;
        }
        let mut proven = Vec::new();
        for same in takes.chunk_by(|left, right| left.0 == right.0) {
            let table = same[0].0;
            let Some(of) = self
                .type_at(table - 8)
                .filter(|of| class.types.contains(of))
            else {
                continue;
            };
            let is_table = match special.kind {
                Kind::Constructor | Kind::BaseConstructor => {
                    same.len() == 1 && of == class.own && self.makes_once(class, table, code)
                }
                Kind::Destructor => true,
                Kind::Deleting => {
                    same.iter().all(|take| own.binary_search(&take.1).is_ok())
                        && !self.called(code).any(|(kind, called)| {
                            matches!(kind, Kind::Destructor | Kind::Deleting)
                                && called.own == class.own
                        })
                        && self
                            .destructors
                            .get(&special.table)
                            .and_then(|start| {
                                self.with_code(*start, |code| {
                                    code.takes(|target| target == table).len()
                                })
                            })
                            .is_some_and(|count| count == same.len())
                }
            };
            if is_table {
                proven.extend(
                    same.iter()
                        .map(|take| take.1)
                        .filter(|take| own.binary_search(take).is_ok()),
                );
            }
        }
        proven.sort_unstable();
        proven
    }

    /// What the calls of the code may construct or destroy.
    fn called<'b>(&'b self, code: &'b Code<'_>) -> impl Iterator<Item = &'b (Kind, Rc<Class>)> {
        code.callees()
            .filter_map(|callee| self.address_of(&callee))
            .filter_map(|address| self.callees.get(&address))
            .flatten()
    }

    fn address_of(&self, callee: &Callee) -> Option<u64> {
        match *callee {
            Callee::At(address) => Some(address),
            Callee::Through(slot) => (self.source.pointer)(slot, &self.source.word(slot)?),
        }
    }

    /// Whether a constructor of `class` that takes `table`, the class's, once
    /// does so to make the object: no other constructor of the class is
    /// called that would. The compiler may have moved the end of this one to
    /// a function of its own, which then has neither.
    fn makes_once(&self, class: &Class, table: u64, code: &Code<'_>) -> bool {
        let makes = |code: &Code<'_>| {
            self.called(code)
                .any(|(kind, called)| is_constructor(*kind) && called.types.contains(&class.own))
        };
        !makes(code)
            && code
                .callees()
                .filter_map(|callee| self.address_of(&callee))
                .filter(|address| self.parts.contains(address))
                .all(|part| {
                    self.with_code(part, |code| {
                        !makes(code)
                            && code.takes(|target| target == table).is_empty()
                            && !code
                                .callees()
                                .filter_map(|callee| self.address_of(&callee))
                                .any(|address| address != part && self.parts.contains(&address))
                    })
                    .unwrap_or(false)
                })
    }

    /// Asks something of the code of the function at `start`.
    fn with_code<T>(&self, start: u64, ask: impl FnOnce(&Code<'_>) -> T) -> Option<T> {
        let function = self.source.index.at_entry(start)?;
        let bytes = mapped_bytes(self.source.image, function.address, function.end);
        if bytes.is_empty() || bytes.len() as u64 != function.end - function.address {
            return None;
        }
        Code::new(function.address, &bytes, false, self.source.is_function).map(|code| ask(&code))
    }
}

fn is_constructor(kind: Kind) -> bool {
    matches!(kind, Kind::Constructor | Kind::BaseConstructor)
}

/// Whether a name may be that of something else in another source file: it is
/// in a namespace without a name, or a lambda, a type without a name, a static
/// function or a static variable is among the arguments of its template. Or
/// it is a part of a function, or what the compiler made of one, which may
/// take other arguments.
fn is_of_one_file(name: &str) -> bool {
    const PARTS: [&str; 6] = [".", "@", "_GLOBAL__N_", "Ul", "Ut", "ZL"];
    PARTS.iter().any(|part| name.contains(part))
}

#[cfg(test)]
mod tests {
    use super::is_of_one_file;

    #[test]
    fn a_name_another_source_file_may_have_too_is_told() {
        for name in [
            "_ZN12_GLOBAL__N_14BothC2Ev",
            "_ZN3BoxIUlvE_EC2Ev",
            "_ZN3BoxIZL4makevE1AEC2Ev",
            "_ZN4BothC2Ev.part.0",
        ] {
            assert!(is_of_one_file(name), "{name}");
        }
        assert!(!is_of_one_file("_ZN2ns3BoxIiEC2Ev"));
    }
}
