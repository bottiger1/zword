//! Which names tell that two functions of two builds are the same one.
//!
//! A name both builds show is no proof as such. The compiler numbers lambdas
//! and types without a name in the order they are written in, and the copies
//! it makes of functions; a static function's name is taken by another file's
//! as soon as that has one. So a name counts only where all of this holds:
//!
//! - it is an export, or a symbol of global or weak binding, of the function;
//! - no other address has it, in either build;
//! - it is a plain identifier, or a mangled C++ name of which every part is on
//!   the list of [`listed_name`]: names, and types made of names. A value is
//!   none of them, as a template has an enumerator by its number, and an array
//!   its length, which another function gets when the source changes.
//!
//! What is not known to be such a name is none. One that a macro
//! (`__COUNTER__`) or a code generator numbers cannot be told from others.

use std::collections::{HashMap, hash_map::Entry};

use anyhow::Result;

use super::{
    Prepared, listed_name,
    matcher::{basis, observed_name, thunk_import},
};
use crate::{demangle_display::demangle, function_index::FunctionIndex, onecall::Session, symbols};

const MAX_ROWS: usize = 1_000_000;
const MAX_TEXT_BYTES: usize = 64 * 1024 * 1024;

/// The address of each name that other modules or files refer to a function
/// by; None where the file gives the name to several, or to a local one too.
type Addresses = HashMap<String, Option<u64>>;

/// The names an image gives to the outside.
#[derive(Default)]
pub(super) struct Globals {
    addresses: Addresses,
    /// The names of objects by address, each with the object's size where the
    /// file has it. A name without a type, as the linker's `__bss_start` and
    /// `_end`, is of no object, though the first or the last one lies there.
    objects: HashMap<u64, Vec<(String, Option<u64>)>>,
}

/// The names an image gives to the outside. Empty where its tables are not
/// read in full, so that no name is taken for the only one of its kind.
pub(super) fn globals(session: &Session<'_>) -> Result<Globals> {
    let mut globals = Globals::default();
    let Ok((snapshot, image)) = session.image()? else {
        return Ok(globals);
    };
    let Globals { addresses, objects } = &mut globals;
    let mut add = |name: &str, address: Option<u64>| match addresses.entry(name.to_owned()) {
        Entry::Vacant(entry) => {
            entry.insert(address);
        }
        Entry::Occupied(mut entry) => {
            if *entry.get() != address {
                entry.insert(None);
            }
        }
    };
    let mut object = |name: &str, address: u64, size: Option<u64>| {
        let names = objects.entry(address).or_default();
        if !names.iter().any(|known| known.0 == name) {
            names.push((name.to_owned(), size));
        }
    };
    if image.info.format == "pe" {
        let Ok((exports, false)) = image.pe_named_exports(MAX_ROWS) else {
            return Ok(globals);
        };
        for (name, address) in &exports {
            let Some(name) = name else {
                continue;
            };
            add(name, Some(*address));
            if !image.is_executable_address(*address) {
                object(name, *address, None);
            }
        }
    } else if image.info.format == "elf" {
        let read = symbols::collect(session.root, snapshot, MAX_ROWS, MAX_TEXT_BYTES);
        let Ok(Some(read)) = read else {
            return Ok(globals);
        };
        if read.partial || read.total > read.rows.len() || read.address_kind != "virtual_address" {
            return Ok(globals);
        }
        for row in &read.rows {
            if let Some(address) = row.address
                && !matches!(row.kind, "section" | "file")
            {
                let global = matches!(row.binding, "global" | "weak");
                let name = unversioned(&row.name);
                add(name, global.then_some(address));
                if row.kind == "object" {
                    object(name, address, row.size.filter(|size| *size != 0));
                }
            }
        }
    }
    Ok(globals)
}

/// An ELF name without the version a linker writes after it.
fn unversioned(name: &str) -> &str {
    match name.find('@') {
        Some(at) if at > 0 && !name.starts_with('?') => &name[..at],
        _ => name,
    }
}

/// Per pair of the diff, whether a name of its own proves it.
pub(super) fn proven(prepared: &Prepared, globals: [&Globals; 2]) -> Vec<bool> {
    let indexes: [&FunctionIndex; 2] = [&prepared.old_index, &prepared.new_index];
    let counts = [&prepared.old_features, &prepared.new_features].map(|it| it.functions.len());
    let thunks = [0, 1].map(|side| {
        let mut thunks: HashMap<&str, usize> = HashMap::new();
        for ordinal in 0..counts[side] {
            if let Some(import) = thunk_import(indexes[side], ordinal) {
                *thunks.entry(import).or_default() += 1;
            }
        }
        thunks
    });
    let proven = |pair: &super::matcher::Pair| {
        if !matches!(pair.basis, basis::NAME | basis::IMPORT_THUNK) {
            return false;
        }
        let ends = [pair.old as usize, pair.new as usize];
        let imports = [0, 1].map(|side| thunk_import(indexes[side], ends[side]));
        let name = match imports {
            // The jump to an import, where there is one of it.
            [Some(old), Some(new)] => {
                return old == new
                    && (0..2).all(|side| thunks[side].get(old) == Some(&1))
                    && identifies(unversioned(old));
            }
            [None, None] => {
                let names = [0, 1].map(|side| observed_name(indexes[side], ends[side]));
                match names {
                    [Some(old), Some(new)] if old == new => unversioned(old),
                    _ => return false,
                }
            }
            _ => return false,
        };
        (0..2).all(|side| {
            let address = indexes[side].function(ends[side]).address;
            globals[side].addresses.get(name) == Some(&Some(address))
        }) && identifies(name)
    };
    prepared.diff.pairs.iter().map(proven).collect()
}

/// Where the names of its own that the object at `address` of the old build
/// has are in the new one, each with whether the object has the same size, where
/// both files say it.
pub(super) fn objects(globals: [&Globals; 2], address: u64) -> Vec<(u64, Option<bool>)> {
    let of = |side: usize, name: &str| globals[side].addresses.get(name).copied().flatten();
    let names = globals[0].objects.get(&address).into_iter().flatten();
    names
        .filter(|(name, _)| of(0, name) == Some(address) && is_variable(name))
        .filter_map(|(name, size)| {
            let new = of(1, name)?;
            let there = globals[1].objects.get(&new)?;
            let (_, other) = there.iter().find(|other| other.0 == *name)?;
            Some((new, size.zip(*other).map(|(old, new)| old == new)))
        })
        .collect()
}

/// [`identifies`] for the name of a variable, which has its scopes in a
/// mangled name, but no types.
fn is_variable(name: &str) -> bool {
    let known = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    if name.starts_with("_ZN") {
        return name.bytes().all(known)
            && !name.contains("_GLOBAL__")
            && listed_name::itanium_variable(name)
            && demangle(name).is_some();
    }
    !name.starts_with("_Z") && !name.starts_with('?') && identifies(name)
}

/// Whether a global name says which function it is, and not only in which
/// order the compiler came to it.
fn identifies(name: &str) -> bool {
    let known = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'?' | b'@');
    // A `.` or `$` begins what the compiler adds: a copy's number, a handler.
    if name.is_empty()
        || !name.bytes().all(known)
        || ["_GLOBAL__", "__tcf_", "?A0x"]
            .iter()
            .any(|made| name.contains(made))
    {
        return false;
    }
    // Every part is on a list, and the demangler agrees that it is a name.
    if name.starts_with('?') {
        return listed_name::msvc(name) && demangle(name).is_some();
    }
    if name.contains(['?', '@']) || name.as_bytes()[0].is_ascii_digit() {
        return false;
    }
    if name.starts_with("_Z") {
        return listed_name::itanium(name) && demangle(name).is_some();
    }
    // The mangling of other languages, which is not read here.
    let other = |prefix: &str| {
        name.strip_prefix(prefix)
            .and_then(|rest| rest.bytes().next())
            .is_some_and(|byte| byte.is_ascii_digit() || byte.is_ascii_uppercase())
    };
    !other("_R") && !other("_D") && !name.starts_with("__Z")
}

#[cfg(test)]
mod tests {
    use super::{identifies, is_variable};

    #[test]
    fn a_name_the_compiler_numbers_or_a_file_keeps_is_no_proof() {
        for name in [
            "volume_set",
            "_start",
            "Utility_Ul_E_",
            "_Z4areaP4Item",
            "_ZN4Util5applyERK4Item",
            "_ZN3UltC1Ev",
            "_ZNSt6vectorIiSaIiEE9push_backERKi",
            "_Z3putI4ItemEvRT_i",
            "_ZN4ListI5FieldE3L5EEv",
            "?area@@YAHPEAUItem@@@Z",
            "??0Util@@QEAA@XZ",
        ] {
            assert!(identifies(name), "{name}");
        }
        for name in [
            "",
            "reset.lto_priv.0",
            "area.constprop.1",
            "area.part.0",
            "walk$1",
            "area.cold",
            "__tcf_0",
            "_GLOBAL__sub_I_area",
            // In a namespace without a name.
            "_ZN12_GLOBAL__N_14areaEv",
            "?area@?A0x1234abcd@@YAHXZ",
            // A lambda, one among template arguments, and a type without name.
            "_ZZ16register_optionsvENKUlR8SettingsiE_clES0_i",
            "_ZZ16register_optionsvENUlR8SettingsiE0_4_FUNES0_i",
            "_ZN4ListIZ4initvEUlvE_E4pushEv",
            "_ZN6HolderUt_4pushEv",
            "_ZN6HolderUt0_4pushEv",
            // Of a class in a function: another one there has the next number.
            "_ZZ4initvEN5Local3runEv",
            "_ZZ4initvEN5Local3runEv_0",
            "_ZN4ListIZ4initvE5LocalE4pushEv",
            "?run@Local@?1??init@@YAXXZ@QEAAXXZ",
            "?run@<lambda_1>@@QEAAXXZ",
            "?run@<unnamed-type-one>@@QEAAXXZ",
            "?dtor$0@?0??init@@YAXXZ@4HA",
            // By a value or a length.
            "_Z9set_fieldIL5Field1EEvR8Settingsi",
            "_Z7set_keyIXtl3KeyEEEvR8Settingsi",
            "?clear@@YAXAEAY04H@Z",
            "_ZThn16_N4Tree4walkEv",
            // Not read in full.
            "_ZN4area",
            "_ZQ",
            "?area",
            "_RNvC4main4area",
            "_D4main4areaFZv",
        ] {
            assert!(!identifies(name), "{name}");
        }
    }

    #[test]
    fn a_variable_has_a_name_of_its_own_as_a_function_does() {
        for name in [
            "volume",
            "_ZN4Util5limitE",
            "_ZN4ListI4ItemE5emptyE",
            "_ZN12_Allocations5countE",
        ] {
            assert!(is_variable(name), "{name}");
        }
        for name in [
            "volume.0",
            "state.lto_priv.1",
            "_ZTV4Util",
            "_ZGVN4Util5limitE",
            "_ZZ4initvE5count",
            "_ZN12_GLOBAL__N_15countE",
            "_ZN4ListILi3EE5emptyE",
            "_ZN4Util4areaEv",
            "?volume@@3HA",
        ] {
            assert!(!is_variable(name), "{name}");
        }
    }
}
