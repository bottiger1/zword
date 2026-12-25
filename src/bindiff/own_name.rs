//! Which names tell that two functions of two builds are the same one.
//!
//! A name both builds show is no proof as such. The compiler numbers lambdas
//! and types without a name in the order they are written in, and the copies
//! it makes of functions; a static function's name is taken by another file's
//! as soon as that has one. So a name counts only where all of this holds:
//!
//! - it is an export, or a symbol of global or weak binding, of the function;
//! - no other address has it, in either build;
//! - it is a plain identifier, or a mangled C++ name that is read in full and
//!   in which nothing is numbered, a value, local to a function or to a file. The
//!   name of a template has an enumerator by its number, and an array by its
//!   length, which another one gets when the source changes.
//!
//! What is not known to be such a name is none. One that a macro
//! (`__COUNTER__`) or a code generator numbers cannot be told from others.

use std::collections::{HashMap, hash_map::Entry};

use anyhow::Result;

use super::{
    Prepared,
    matcher::{basis, observed_name, thunk_import},
};
use crate::{
    demangle_display::parts_of_name, function_index::FunctionIndex, onecall::Session, symbols,
};

const MAX_ROWS: usize = 1_000_000;
const MAX_TEXT_BYTES: usize = 64 * 1024 * 1024;

/// The address of each name that other modules or files refer to a function
/// by; None where the file gives the name to several, or to a local one too.
pub(super) type Globals = HashMap<String, Option<u64>>;

/// The names an image gives to the outside. Empty where its tables are not
/// read in full, so that no name is taken for the only one of its kind.
pub(super) fn globals(session: &Session<'_>) -> Result<Globals> {
    let mut globals = Globals::new();
    let Ok((snapshot, image)) = session.image()? else {
        return Ok(globals);
    };
    let mut add = |name: &str, address: Option<u64>| match globals.entry(name.to_owned()) {
        Entry::Vacant(entry) => {
            entry.insert(address);
        }
        Entry::Occupied(mut entry) => {
            if *entry.get() != address {
                entry.insert(None);
            }
        }
    };
    if image.info.format == "pe" {
        let Ok((base, page)) = image.pe_discovery_exports(MAX_ROWS) else {
            return Ok(globals);
        };
        if page.next_offset.is_some() {
            return Ok(globals);
        }
        for export in &page.records {
            if let Some(name) = &export.name {
                add(&name.text, base.checked_add(u64::from(export.target_rva)));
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
                add(unversioned(&row.name), global.then_some(address));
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
            globals[side].get(name) == Some(&Some(address))
        }) && identifies(name)
    };
    prepared.diff.pairs.iter().map(proven).collect()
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
    if name.starts_with('?') {
        // Local scopes, unnamed namespaces and helpers are in backquotes.
        return parts_of_name(name).is_some_and(|text| {
            !["`", "<lambda", "<unnamed"]
                .iter()
                .any(|made| text.contains(made))
        });
    }
    if name.contains(['?', '@']) || name.as_bytes()[0].is_ascii_digit() {
        return false;
    }
    if name.starts_with("_Z") || name.starts_with("__Z") {
        return parts_of_name(name).is_some_and(|parts| {
            ![
                "Local(",
                "LocalSourceName(",
                "UnnamedType(",
                "ClosureType(",
                "CloneSuffix(",
                "BlockInvoke(",
                "GlobalCtorDtor(",
                "GuardTemporary(",
                // The number of an enumerator or a size, as an argument.
                "SimpleExpression(",
                "Primary(",
                "Literal(",
                "DimensionNumber(",
            ]
            .iter()
            .any(|made| parts.contains(made))
        });
    }
    // The mangling of other languages, which is not read here.
    let other = |prefix: &str| {
        name.strip_prefix(prefix)
            .and_then(|rest| rest.bytes().next())
            .is_some_and(|byte| byte.is_ascii_digit() || byte.is_ascii_uppercase())
    };
    !other("_R") && !other("_D")
}

#[cfg(test)]
mod tests {
    use super::identifies;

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
            "_ZThn16_N4Tree4walkEv",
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
            // Of a template by a value: an enumerator, a number, a function, an
            // array's length, and in the type of a parameter.
            "_Z9set_fieldIL5Field1EEvR8Settingsi",
            "_Z3getILi3EEii",
            "_Z4callIXadL_Z4areavEEEvv",
            "_Z4callIL_Z4areavEEvv",
            "_ZN4ListIiLm4EE4pushEi",
            "_Z4showIA6_cEvRKT_",
            "_Z4sizeRK4ListIiLj8EE",
            "??$set_field@$00@@YAXAEAUSettings@@H@Z",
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
}
