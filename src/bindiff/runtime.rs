//! Which functions and objects of an ELF image are the C++ runtime's own:
//! those of libsupc++, libstdc++ and libgcc that a static link took from the
//! archives, as against what the program defines.
//!
//! One build may link the runtime into the image and the other import it
//! from a shared library. The code that calls it is the same, and so is the
//! name; what differs is how the name is bound. The diff tells such a change
//! apart (see `matcher::change::RUNTIME_IMPORT`), but only on proof that the
//! definition is the runtime's. A name is none: a program may define
//! `operator delete`, or `__cxa_throw`, itself.
//!
//! The proof is where the definition lies. A linker lays out the members it
//! takes from an archive one after the other, and it takes a member only for
//! a name that is still undefined when it reads the archive. So what the
//! program defines comes before the members of the runtime's archive, among
//! or after the program's own functions. A definition is the runtime's where,
//! on either side of it, only names of the runtime's own spaces lie between
//! it and a function that nothing but the runtime defines ([`is_witness`]).
//!
//! What can go wrong: a linker told to order functions one by one (a symbol
//! ordering file), or one that takes every object before any archive while
//! it keeps the order of its command line, may put a function of the program
//! between two of the runtime's. And the proof is of the definition alone:
//! which function an import reaches is up to the modules of the process.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::function_index::{ExtentKind, FunctionIndex, NameKind};

/// Prefixes of the names only the C++ runtime, the standard library and the
/// compiler's support library use for functions. The program has some of them
/// too: instances of the library's templates and inline functions, and what
/// it replaces.
const SPACES: &[&str] = &[
    "__cxa_",
    "__gxx_",
    "__gcc_personality",
    "__dynamic_cast",
    "_ZN10__cxxabiv1",
    "_ZNK10__cxxabiv1",
    "_ZNSt",
    "_ZNKSt",
    "_ZSt",
    "_ZNSs",
    "_ZNKSs",
    "_ZN9__gnu_cxx",
    "_ZNK9__gnu_cxx",
    "_ZGTtN",
    "_Znw",
    "_Zna",
    "_Zdl",
    "_Zda",
    "_Unwind_",
    "__frame_state_for",
    "__register_frame",
    "__deregister_frame",
];

/// The runtime's own helpers whose names are in none of those spaces: of
/// the exception globals, the emergency pool, the personality routine, the
/// guards of static variables, the demangler, and the unwinder.
/// Without the suffix of a copy the compiler made (`.part.0`, `.cold`).
const HELPERS: &[&str] = &[
    "_ZN12_GLOBAL__N_14pool",
    "_ZNK12_GLOBAL__N_14pool",
    "_ZN12_GLOBAL__N_1L20buffer_size_in_bytesE",
    "_ZN12_GLOBAL__N_110get_globalEv",
    "_ZN12_GLOBAL__N_116__eh_globals_init",
    "_GLOBAL__sub_I_eh_alloc.cc",
    "_GLOBAL__sub_I__ZN9__gnu_cxx9__freeresEv",
    "_Z41__static_initialization_and_destruction_0",
    "_ZL21size_of_encoded_valueh",
    "_ZL21base_of_encoded_valuehP15_Unwind_Context",
    "_ZL18read_encoded_valueP15_Unwind_Context",
    "_ZL28read_encoded_value_with_baseh",
    "_ZL12read_uleb128PKhPm",
    "_ZL12read_sleb128PKhPl",
    "_ZL17parse_lsda_headerP15_Unwind_Context",
    "_ZL15get_ttype_entryP16lsda_header_info",
    "_ZL16get_adjusted_ptrPKSt9type_info",
    "_ZL20check_exception_specP16lsda_header_info",
    "_ZL20empty_exception_specP16lsda_header_info",
    "_ZL21save_caught_exceptionP17_Unwind_Exception",
    "_ZL24restore_caught_exceptionP17_Unwind_Exception",
    "_ZZ21__cxa_call_unexpected",
    "_Z18__test_and_acquirePl",
    "_Z17__set_and_releasePl",
    "_Z9__acquirePl",
    "__gcclibcxx_demangle_callback",
    "size_of_encoded_value",
    "base_of_encoded_value",
    "read_encoded_value",
    "read_uleb128",
    "read_sleb128",
    "execute_stack_op",
    "execute_cfa_program",
    "init_dwarf_reg_size_table",
    "init_object",
    "init_object_mutex",
    "add_fdes",
    "count_fdes",
    "classify_object_over_fdes",
    "linear_search_fdes",
    "search_object",
    "fde_",
    "frame_downheap",
    "frame_heapsort",
    "get_cie_encoding",
    "get_pc_range",
    "release_registered_frames",
    "d_",
    "next_is_type_qual",
    "is_designated_init",
    "is_ctor_or_dtor",
    "is_ctor_dtor_or_conversion",
    "is_fnqual_component_type",
    "has_return_type",
    "btree_",
    "version_lock_",
];

/// Functions of the runtime that no header defines inline and no program
/// has cause to define, by the first part of the name.
const WITNESSES: &[&str] = &[
    "_ZNSt9type_infoD",
    "_ZNKSt9type_info14__is_pointer_p",
    "_ZNKSt9type_info15__is_function_p",
    "_ZNSt9exceptionD",
    "_ZNKSt9exception4what",
    "_ZNSt9bad_allocD",
    "_ZNKSt9bad_alloc4what",
    "_ZNSt8bad_castD",
    "_ZNKSt8bad_cast4what",
    "_ZNSt10bad_typeidD",
    "_ZNKSt10bad_typeid4what",
    "_ZNSt13bad_exceptionD",
    "_ZNKSt13bad_exception4what",
    "_ZN9__gnu_cxx20recursive_init_errorD",
    "_ZN9__gnu_cxx27__verbose_terminate_handlerE",
    // Of libgcc's unwinder, by the names no other unwinder has.
    "_Unwind_DebugHook",
    "_Unwind_Find_FDE",
    "uw_frame_state_for",
    "uw_update_context_1",
    "uw_install_context_1",
];

/// The standard library's classes whose destructor its headers declare and
/// do not define: their virtual tables and type information are where that
/// is, in the archive.
const CLASSES: &[&str] = &[
    "St9type_info",
    "St9exception",
    "St9bad_alloc",
    "St8bad_cast",
    "St10bad_typeid",
    "St13bad_exception",
    "St11logic_error",
    "St12domain_error",
    "St16invalid_argument",
    "St12length_error",
    "St12out_of_range",
    "St13runtime_error",
    "St11range_error",
    "St14overflow_error",
    "St15underflow_error",
    "St12system_error",
];

/// The mangled names of the types whose type information the runtime itself
/// has, and a pointer to them (`Pi`, `PKi`), beside `__fundamental_type_info`.
const FUNDAMENTAL: &[&str] = &[
    "v", "b", "c", "a", "h", "s", "t", "i", "j", "l", "m", "x", "y", "n", "o", "w", "Ds", "Di",
    "Du", "Dn", "f", "d", "e", "g",
];

/// The class that a virtual table or type information the runtime may define
/// belongs to, by its mangled name: for the type information of a
/// fundamental type, the class of that information.
fn class_of(data: &str) -> Option<&str> {
    let class = ["_ZTV", "_ZTI", "_ZTS"]
        .iter()
        .find_map(|kind| data.strip_prefix(kind))?;
    if !data.starts_with("_ZTV") {
        let pointee = class.strip_prefix("PK").or(class.strip_prefix('P'));
        if FUNDAMENTAL.contains(&pointee.unwrap_or(class)) {
            return Some("N10__cxxabiv123__fundamental_type_infoE");
        }
    }
    let of_type_information = class
        .strip_prefix("N10__cxxabiv1")
        .and_then(|nested| nested.strip_suffix('E'))
        .and_then(member_class)
        .is_some_and(|(class, rest)| class.ends_with("_type_info") && rest.is_empty());
    (of_type_information || CLASSES.contains(&class)).then_some(class)
}

/// The first part of a mangled name that a length starts, and what follows.
fn member_class(member: &str) -> Option<(&str, &str)> {
    let digits = member.bytes().take_while(u8::is_ascii_digit).count();
    let length = member[..digits].parse::<usize>().ok()?;
    member[digits..].split_at_checked(length)
}

/// The destructor that `class`'s virtual table comes with: a compiler emits
/// the table and the type information where that function is defined.
fn destructors(class: &str) -> [String; 3] {
    let nested = class
        .strip_prefix('N')
        .and_then(|inner| inner.strip_suffix('E'))
        .unwrap_or(class);
    ["D0Ev", "D1Ev", "D2Ev"].map(|which| format!("_ZN{nested}{which}"))
}

/// Whether a function of this name may be the runtime's.
fn in_spaces(name: &str) -> bool {
    SPACES.iter().any(|space| name.starts_with(space))
        // The runtime's file-local helpers for threads, which each of its
        // units has a copy of.
        || name.starts_with("_ZL") && name.contains("__gthread_")
        || name.starts_with("_ZL") && name.contains("__gxx_")
        || name.starts_with("uw_")
        || HELPERS.iter().any(|helper| name.starts_with(helper))
}

/// Whether nothing but the runtime defines a function of this name.
fn is_witness(name: &str) -> bool {
    WITNESSES.iter().any(|witness| name.starts_with(witness))
        // A member of a class of type information.
        || ["_ZN10__cxxabiv1", "_ZNK10__cxxabiv1"]
            .iter()
            .filter_map(|space| name.strip_prefix(space))
            .filter_map(member_class)
            .any(|(class, _)| class.ends_with("_type_info"))
}

/// Whether a name may be one of the runtime's, a function's or that of a
/// virtual table or of type information. Where it is defined says
/// whether it is (see [`definitions`]).
pub(crate) fn is_name(name: &str) -> bool {
    in_spaces(name) || class_of(name).is_some()
}

/// The names a build's tables give to one address alone, that address, and
/// whether they name a function.
fn observed(index: &FunctionIndex) -> HashMap<&str, Option<(u64, bool)>> {
    let mut places: HashMap<&str, Option<(u64, bool)>> = HashMap::new();
    for ordinal in 0..index.name_count() {
        let name = index.name(ordinal);
        if matches!(name.kind, NameKind::Function | NameKind::Data)
            && name.inferred_from.is_none()
            && !name.name.is_empty()
        {
            let place = (name.address, name.kind == NameKind::Function);
            places
                .entry(name.name)
                .and_modify(|known| {
                    if *known != Some(place) {
                        *known = None;
                    }
                })
                .or_insert(Some(place));
        }
    }
    places
}

/// More bytes than a linker leaves between two functions to align the
/// second.
const MAX_PADDING: u64 = 64;

/// What an address of an image's code says of the functions beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Witness,
    /// May be the runtime's or the program's.
    Either,
    Program,
}

/// The names of the runtime's functions and type information that the image
/// itself defines, with their addresses, where that is proven.
pub(crate) fn definitions(index: &FunctionIndex) -> HashMap<&str, u64> {
    if index.header.format != "elf" {
        return HashMap::new();
    }
    let observed = observed(index);
    let mut sorts: BTreeMap<u64, Sort> = (0..index.len())
        .map(|ordinal| (index.function(ordinal).address, Sort::Program))
        .collect();
    let mut named: BTreeMap<u64, Vec<&str>> = BTreeMap::new();
    for ordinal in 0..index.name_count() {
        let name = index.name(ordinal);
        if name.kind == NameKind::Function && name.inferred_from.is_none() {
            named.entry(name.address).or_default().push(name.name);
        }
    }
    for (address, names) in &named {
        // A linker that folds functions of one code may give the runtime's
        // the address of one of the program's.
        let sort = if !names.iter().all(|name| in_spaces(name)) {
            Sort::Program
        } else if names.iter().any(|name| is_witness(name)) {
            Sort::Witness
        } else {
            Sort::Either
        };
        sorts.insert(*address, sort);
    }
    // Code between two functions that no table gives the extent of may be a
    // function of the program's that the index has no start of.
    for ordinal in 0..index.len() {
        let function = index.function(ordinal);
        let known = function.extent_kind() == ExtentKind::Declared;
        let end = if known {
            function.end
        } else {
            function.address
        };
        let next = sorts.range(function.address + 1..).next();
        if let Some((next, _)) = next
            && *next > end
            && (!known || *next - end >= MAX_PADDING)
        {
            sorts
                .entry(end.max(function.address + 1))
                .or_insert(Sort::Program);
        }
    }
    let sorts: Vec<(u64, Sort)> = sorts.into_iter().collect();
    let proven = runtime_run(&sorts.iter().map(|row| row.1).collect::<Vec<_>>());
    let functions: HashSet<u64> = sorts
        .iter()
        .zip(proven)
        .filter(|(_, proven)| *proven)
        .map(|((address, _), _)| *address)
        .collect();
    let function = |name: &str| match observed.get(name) {
        Some(Some((address, true))) => functions.contains(address),
        _ => false,
    };
    observed
        .iter()
        .filter_map(|(name, place)| {
            let (address, is_function) = (*place)?;
            let proven = if is_function {
                in_spaces(name) && functions.contains(&address)
            } else {
                class_of(name)
                    .is_some_and(|class| destructors(class).iter().any(|name| function(name)))
            };
            proven.then_some((*name, address))
        })
        .collect()
}

/// Which functions, in the order of their addresses, have on either side a
/// witness with no function of the program's between; a witness is its own.
fn runtime_run(sorts: &[Sort]) -> Vec<bool> {
    let reached = |order: &mut dyn Iterator<Item = usize>| {
        let mut seen = vec![false; sorts.len()];
        let mut witness = false;
        for at in order {
            match sorts[at] {
                Sort::Witness => witness = true,
                Sort::Either => {}
                Sort::Program => witness = false,
            }
            seen[at] = witness;
        }
        seen
    };
    let before = reached(&mut (0..sorts.len()));
    let after = reached(&mut (0..sorts.len()).rev());
    before.iter().zip(after).map(|(a, b)| *a && b).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_definition_is_the_runtimes_only_between_two_of_its_own() {
        let sort = |name: &str| {
            if is_witness(name) {
                Sort::Witness
            } else if in_spaces(name) {
                Sort::Either
            } else {
                Sort::Program
            }
        };
        let proven =
            |names: &[&str]| runtime_run(&names.iter().map(|name| sort(name)).collect::<Vec<_>>());
        // The program's own, last of its functions or among them.
        assert_eq!(
            proven(&["main", "_ZdlPv", "_ZNSt9exceptionD1Ev", "_ZdaPv"]),
            [false, false, true, false]
        );
        assert_eq!(
            proven(&["_ZNSt9exceptionD1Ev", "f", "_ZdlPv", "_ZNSt9exceptionD0Ev"]),
            [true, false, false, true]
        );
        // The archive's, with its neighbours.
        assert_eq!(
            proven(&[
                "main",
                "_ZNSt9bad_allocD1Ev",
                "_ZdlPv",
                "_ZdlPvm",
                "__cxa_guard_acquire",
                "_ZN9__gnu_cxx20recursive_init_errorD1Ev",
            ]),
            [false, true, true, true, true, true]
        );
        // Names a program may define tell nothing of each other.
        assert_eq!(
            proven(&["__cxa_throw", "_ZdlPv", "__cxa_guard_acquire"]),
            [false; 3]
        );
    }

    #[test]
    fn type_information_is_the_runtimes_by_its_class() {
        assert!(is_name("_ZTVN10__cxxabiv121__vmi_class_type_infoE"));
        assert!(is_name("_ZTISt9type_info"));
        assert!(!is_name("_ZTI4Node"));
        assert!(!is_name("_ZTVN10__cxxabiv14NodeE"));
        assert!(is_name("_ZTVSt9exception"));
        for (name, theirs) in [
            ("_ZTIi", true),
            ("_ZTSPKc", true),
            ("_ZTVi", false),
            ("_ZTIPi", true),
            ("_ZTIPPi", false),
            ("_ZTISt6vectorIiSaIiEE", false),
        ] {
            assert_eq!(is_name(name), theirs, "{name}");
        }
        assert_eq!(
            destructors("N10__cxxabiv117__class_type_infoE")[1],
            "_ZN10__cxxabiv117__class_type_infoD1Ev"
        );
        assert_eq!(destructors("St9type_info")[0], "_ZNSt9type_infoD0Ev");
        assert!(is_witness(
            "_ZNK10__cxxabiv117__class_type_info10__do_catchEPKSt9type_infoPPvj"
        ));
        assert!(!is_witness("_ZN10__cxxabiv119__foreign_exceptionE"));
        assert!(!is_witness("_ZN10__cxxabiv1L7acquireEPl"));
    }
}
