//! The types an x86-64 ELF catch clause names: the type_info objects that
//! the entries of a language-specific data area's type table refer to
//! ([`crate::lsda::Entry`]).
//!
//! An entry holds a type_info's address, or (`DW_EH_PE_indirect`, what
//! position-independent code uses) the address of a pointer slot the loader
//! fills with it. A slot bound to a named symbol (`R_X86_64_64`,
//! `R_X86_64_GLOB_DAT`) gives the type from the symbol (`_ZTI<type>`); a
//! slot with an `R_X86_64_RELATIVE` relocation, or a plain word, gives the
//! type_info's address. A type_info object starts with its vtable pointer
//! and a pointer to its mangled type name (Itanium C++ ABI 2.9.5), which
//! is read the same way.
//!
//! Relocations are read once per image, the first time a catch asks.

use std::collections::HashMap;

use crate::image::Image;
use crate::lsda::Entry;

/// Relocation rows read for one image, at most.
const MAX_RELOCATIONS: usize = 4_000_000;

/// The slots the loader writes, as far as a type_info reference needs.
#[derive(Default)]
pub(crate) struct Relocations {
    /// `R_X86_64_RELATIVE`: slot -> addend.
    relative: HashMap<u64, u64>,
    /// Slots bound to a named symbol.
    bound: HashMap<u64, String>,
}

impl Relocations {
    pub(crate) fn read(image: &Image) -> Self {
        let relative = image
            .elf_relative_relocations(MAX_RELOCATIONS)
            .map(|(rows, _)| rows.into_iter().collect())
            .unwrap_or_default();
        let bound = crate::classes::elf_symbol_relocations(image)
            .map(|(bound, _, _)| bound)
            .unwrap_or_default();
        Self { relative, bound }
    }
}

/// What a pointer-sized word of the image holds once loaded.
enum Word {
    Address(u64),
    Symbol(String),
}

fn word(image: &Image, relocations: &Relocations, at: u64) -> Option<Word> {
    if let Some(name) = relocations.bound.get(&at) {
        return Some(Word::Symbol(name.clone()));
    }
    if let Some(&addend) = relocations.relative.get(&at) {
        return Some(Word::Address(addend));
    }
    let read = image.read_mapped_bytes(at, 8).ok()?;
    let value = u64::from_le_bytes(read.bytes.get(..8)?.try_into().ok()?);
    (value != 0).then_some(Word::Address(value))
}

/// The type a type_info symbol names: `_ZTI7Failure` -> `7Failure`.
fn symbol_type(name: &str) -> Option<String> {
    let name = name.split('@').next().unwrap_or(name);
    let body = name.strip_prefix("_ZTI")?;
    (!body.is_empty()).then(|| body.to_owned())
}

/// A type_info object's mangled type name, from its name pointer.
fn type_info_name(image: &Image, relocations: &Relocations, type_info: u64) -> Option<String> {
    let Word::Address(name) = word(image, relocations, type_info.checked_add(8)?)? else {
        return None;
    };
    let read = image
        .read_mapped_prefix(name, crate::lsda::MAX_TYPE_NAME_BYTES)
        .ok()?;
    let end = read.bytes.iter().position(|&byte| byte == 0)?;
    let text = std::str::from_utf8(&read.bytes[..end]).ok()?;
    (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_graphic())).then(|| text.to_owned())
}

/// The type_info address and mangled type name (without `_Z`, as a
/// type_info name string spells it) an entry refers to, as far as the
/// image says. A null entry ([`Entry::Any`]) refers to none.
pub(crate) fn resolve(
    image: &Image,
    relocations: &Relocations,
    entry: Entry,
) -> (Option<u64>, Option<String>) {
    let type_info = match entry {
        Entry::Any => return (None, None),
        Entry::TypeInfo(address) => address,
        Entry::Slot(slot) => match word(image, relocations, slot) {
            Some(Word::Symbol(name)) => return (None, symbol_type(&name)),
            Some(Word::Address(address)) => address,
            None => return (None, None),
        },
    };
    (
        Some(type_info),
        type_info_name(image, relocations, type_info),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_info_symbols_give_their_type() {
        assert_eq!(symbol_type("_ZTI7Failure"), Some("7Failure".to_owned()));
        assert_eq!(
            symbol_type("_ZTISt9exception@GLIBCXX_3.4"),
            Some("St9exception".to_owned())
        );
        assert_eq!(symbol_type("_ZTV7Failure"), None);
        assert_eq!(symbol_type("_ZTI"), None);
    }
}
