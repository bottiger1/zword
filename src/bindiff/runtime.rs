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
//! on either side of it, only names of one of its libraries lie between it
//! and a function that nothing but that library defines ([`witness`]).
//! Between two libraries is no proof: an object of the program may be linked
//! there.
//!
//! Every part of a name counts: one that names a type of the program's, as
//! that of a specialisation `std::hash<Mine>` does, is the program's
//! ([`names`]). And of the names that are left only those on a list are told
//! to be the runtime's ([`is_claimed`]): of functions that the library's
//! headers declare at most, that are no template's, and whose names are
//! reserved. The others, inline functions and instances such as
//! `std::vector<int>`'s, any unit may have a copy of.
//!
//! A program may replace the allocation functions and has cause to, and an
//! archive named before its objects, or a linker told to order functions one
//! by one, puts its own between two of the runtime's. Those, and the
//! functions that end the program, are the runtime's only where their code
//! is that of a known copy too ([`known_bodies`]).
//!
//! What can go wrong: a program that defines a name reserved to the runtime
//! (`__cxa_guard_acquire`) in an object that holds no name but such, laid
//! between two members of the archive. And the proof is of the definition
//! alone. An import is known by its name, and one of what a program may
//! replace by the version it asks for too, which says that it was linked
//! against the runtime's library ([`is_version`]); neither says what it
//! reaches in a process.

mod names;

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::{
    function_index::{ExtentKind, FunctionIndex, NameKind},
    image::Image,
};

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
    "_ZN12_GLOBAL__N_14poolC",
    "_ZN12_GLOBAL__N_14pool8allocateE",
    "_ZN12_GLOBAL__N_14pool4freeE",
    "_ZNK12_GLOBAL__N_14pool7in_poolE",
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
];

/// The same of C, whose names say nothing of what the function takes: the
/// whole names, of the demangler in libstdc++ and of the unwinder.
const DEMANGLER: &[&str] = &[
    "__gcclibcxx_demangle_callback",
    "d_abi_tags",
    "d_add_substitution",
    "d_append_buffer",
    "d_append_char",
    "d_append_num",
    "d_append_string",
    "d_array_type",
    "d_bare_function_type",
    "d_call_offset",
    "d_class_enum_type",
    "d_clone_suffix",
    "d_compact_number",
    "d_copy_templates",
    "d_count_templates_scopes",
    "d_ctor_dtor_name",
    "d_cv_qualifiers",
    "d_demangle_callback",
    "d_discriminator",
    "d_dump",
    "d_encoding",
    "d_expr_primary",
    "d_expression",
    "d_expression_1",
    "d_exprlist",
    "d_find_pack",
    "d_function_type",
    "d_get_saved_scope",
    "d_growable_string_append_buffer",
    "d_growable_string_callback_adapter",
    "d_growable_string_init",
    "d_growable_string_resize",
    "d_identifier",
    "d_index_template_argument",
    "d_init_info",
    "d_java_resource",
    "d_lambda",
    "d_local_name",
    "d_lookup_template_argument",
    "d_make_builtin_type",
    "d_make_character",
    "d_make_comp",
    "d_make_ctor",
    "d_make_default_arg",
    "d_make_demangle_mangled_name",
    "d_make_dtor",
    "d_make_empty",
    "d_make_extended_operator",
    "d_make_function_param",
    "d_make_name",
    "d_make_operator",
    "d_make_sub",
    "d_make_template_param",
    "d_mangled_name",
    "d_maybe_module_name",
    "d_maybe_print_designated_init",
    "d_maybe_print_fold_expression",
    "d_name",
    "d_nested_name",
    "d_number",
    "d_number_component",
    "d_operator_name",
    "d_pack_length",
    "d_parmlist",
    "d_parse",
    "d_pointer_to_member_type",
    "d_prefix",
    "d_print_append_buffer",
    "d_print_append_char",
    "d_print_array_type",
    "d_print_buffer_error",
    "d_print_callback",
    "d_print_cast",
    "d_print_comp",
    "d_print_comp_inner",
    "d_print_conversion",
    "d_print_error",
    "d_print_expr_op",
    "d_print_flush",
    "d_print_function_type",
    "d_print_init",
    "d_print_java_identifier",
    "d_print_lambda_parm_name",
    "d_print_mod",
    "d_print_mod_list",
    "d_print_saw_error",
    "d_print_subexpr",
    "d_ref_qualifier",
    "d_save_scope",
    "d_seq_id",
    "d_source_name",
    "d_special_name",
    "d_substitution",
    "d_template_arg",
    "d_template_args",
    "d_template_args_1",
    "d_template_head",
    "d_template_param",
    "d_template_parm",
    "d_type",
    "d_unnamed_type",
    "d_unqualified_name",
    "d_vector_type",
    "has_return_type",
    "is_ctor_dtor_or_conversion",
    "is_ctor_or_dtor",
    "is_designated_init",
    "is_fnqual_component_type",
    "next_is_type_qual",
];
const UNWINDER: &[&str] = &[
    "add_fdes",
    "base_from_cb_data",
    "base_from_object",
    "base_of_encoded_value",
    "binary_search_mixed_encoding_fdes",
    "binary_search_single_encoding_fdes",
    "binary_search_unencoded_fdes",
    "btree_allocate_node",
    "btree_destroy",
    "btree_handle_root_split",
    "btree_insert",
    "btree_lookup",
    "btree_release_tree_recursively",
    "btree_remove",
    "classify_object_over_fdes",
    "count_fdes",
    "end_fde_sort",
    "execute_cfa_program",
    "execute_cfa_program_generic",
    "execute_cfa_program_specialized",
    "execute_stack_op",
    "extract_cie_info",
    "fde_insert",
    "fde_merge",
    "fde_mixed_encoding_compare",
    "fde_mixed_encoding_extract",
    "fde_radixsort",
    "fde_single_encoding_compare",
    "fde_single_encoding_extract",
    "fde_split",
    "fde_unencoded_compare",
    "fde_unencoded_extract",
    "frame_downheap",
    "frame_heapsort",
    "get_cie_encoding",
    "get_pc_range",
    "init_dwarf_reg_size_table",
    "init_object",
    "init_object_mutex",
    "init_object_mutex_once",
    "last_fde",
    "linear_search_fdes",
    "read_encoded_value",
    "read_encoded_value_with_base",
    "read_sleb128",
    "read_uleb128",
    "release_registered_frames",
    "search_object",
    "size_of_encoded_value",
    "start_fde_sort",
    "version_lock_lock_exclusive",
    "version_lock_unlock_exclusive",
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
];

/// The same of libgcc's unwinder, by the names no other unwinder has.
const UNWINDER_WITNESSES: &[&str] = &[
    "_Unwind_DebugHook",
    "_Unwind_Find_FDE",
    "uw_frame_state_for",
    "uw_update_context_1",
    "uw_install_context_1",
];

/// The spaces of [`SPACES`] that are the unwinder's.
const UNWINDER_SPACES: &[&str] = &[
    "__gcc_personality",
    "_Unwind_",
    "__frame_state_for",
    "__register_frame",
    "__deregister_frame",
];

/// An archive whose members a link lays out one after the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Library {
    /// libstdc++, with libsupc++ or that alone.
    Standard,
    /// libgcc_eh.
    Unwinder,
}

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

/// The names a definition or an import of which may be told to be the
/// runtime's, beside those that [`needs_body`] and the classes of
/// [`CLASSES`]: all are declared to programs without a body, or not at all,
/// and reserved. A name that is not known to be so is never told: headers
/// define inline functions and templates of the library, of which any unit
/// has its own copy, and a program may specialise a template for its types.
/// `__cxa_pure_virtual` is left out, which programs do define.
const CLAIMED: &[&str] = &[
    "_Unwind_Backtrace",
    "_Unwind_DeleteException",
    "_Unwind_FindEnclosingFunction",
    "_Unwind_ForcedUnwind",
    "_Unwind_GetCFA",
    "_Unwind_GetDataRelBase",
    "_Unwind_GetGR",
    "_Unwind_GetIP",
    "_Unwind_GetIPInfo",
    "_Unwind_GetLanguageSpecificData",
    "_Unwind_GetRegionStart",
    "_Unwind_GetTextRelBase",
    "_Unwind_RaiseException",
    "_Unwind_Resume",
    "_Unwind_Resume_or_Rethrow",
    "_Unwind_SetGR",
    "_Unwind_SetIP",
    "_ZSt15get_new_handlerv",
    "_ZSt15set_new_handlerPFvvE",
    "_ZSt16__throw_bad_castv",
    "_ZSt17__throw_bad_allocv",
    "_ZSt18uncaught_exceptionv",
    "_ZSt19__throw_logic_errorPKc",
    "_ZSt19__throw_range_errorPKc",
    "_ZSt19uncaught_exceptionsv",
    "_ZSt20__throw_domain_errorPKc",
    "_ZSt20__throw_length_errorPKc",
    "_ZSt20__throw_out_of_rangePKc",
    "_ZSt21__throw_bad_exceptionv",
    "_ZSt21__throw_runtime_errorPKc",
    "_ZSt22__throw_overflow_errorPKc",
    "_ZSt23__throw_underflow_errorPKc",
    "_ZSt24__throw_invalid_argumentPKc",
    "_ZSt24__throw_out_of_range_fmtPKcz",
    "_ZSt25__throw_bad_function_callv",
    "_ZSt28__throw_bad_array_new_lengthv",
    "__cxa_allocate_dependent_exception",
    "__cxa_allocate_exception",
    "__cxa_bad_cast",
    "__cxa_bad_typeid",
    "__cxa_begin_catch",
    "__cxa_call_terminate",
    "__cxa_call_unexpected",
    "__cxa_current_exception_type",
    "__cxa_demangle",
    "__cxa_end_catch",
    "__cxa_free_dependent_exception",
    "__cxa_free_exception",
    "__cxa_get_exception_ptr",
    "__cxa_get_globals",
    "__cxa_get_globals_fast",
    "__cxa_guard_abort",
    "__cxa_guard_acquire",
    "__cxa_guard_release",
    "__cxa_init_primary_exception",
    "__cxa_rethrow",
    "__cxa_throw",
    "__cxa_throw_bad_array_length",
    "__cxa_throw_bad_array_new_length",
    "__dynamic_cast",
    "__gcc_personality_v0",
    "__gxx_personality_v0",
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

/// Whether a definition or an import of this function may be told to be the
/// runtime's.
fn is_claimed(name: &str) -> bool {
    let member = |name: &str| {
        let nested = name.strip_prefix("_ZN")?;
        let nested = nested.strip_prefix('K').unwrap_or(nested);
        let ends = ["D0Ev", "D1Ev", "D2Ev", "4whatEv"];
        let class = ends.iter().find_map(|end| nested.strip_suffix(end))?;
        CLASSES.contains(&class).then_some(())
    };
    CLAIMED.binary_search(&name).is_ok() || needs_body(name) || member(name).is_some()
}

/// Without the suffix of a copy the compiler made (`.part.0`, `.cold`).
fn whole_name(name: &str) -> &str {
    name.split_once('.').map_or(name, |(whole, _)| whole)
}

/// The libraries a function of this name may be of, if any.
fn libraries(name: &str) -> &'static [Library] {
    let whole = whole_name(name);
    let starts = |list: &[&str]| list.iter().any(|start| name.starts_with(start));
    if starts(UNWINDER_SPACES) || name.starts_with("uw_") || UNWINDER.contains(&whole) {
        &[Library::Unwinder]
    } else if file_local(whole, "__gthread_") {
        // File-local helpers for threads, of which each unit has a copy.
        &[Library::Standard, Library::Unwinder]
    } else if starts(SPACES) && (!whole.starts_with("_Z") || names::is_the_librarys(whole))
        || starts(HELPERS)
        || DEMANGLER.contains(&whole)
        || file_local(whole, "__gxx_")
    {
        &[Library::Standard]
    } else {
        &[]
    }
}

/// Whether this is a file-local function whose own name starts so.
fn file_local(name: &str, start: &str) -> bool {
    name.strip_prefix("_ZL")
        .and_then(member_class)
        .is_some_and(|(own, _)| own.starts_with(start))
}

/// Whether a function of this name may be the runtime's.
fn in_spaces(name: &str) -> bool {
    !libraries(name).is_empty()
}

/// The library that alone defines a function of this name, if one does.
fn witness(name: &str) -> Option<Library> {
    if UNWINDER_WITNESSES
        .iter()
        .any(|known| name.starts_with(known))
    {
        return Some(Library::Unwinder);
    }
    let member = ["_ZN10__cxxabiv1", "_ZNK10__cxxabiv1"]
        .iter()
        .filter_map(|space| name.strip_prefix(space))
        .filter_map(member_class)
        .any(|(class, _)| class.ends_with("_type_info"));
    (member || WITNESSES.iter().any(|known| name.starts_with(known))).then_some(Library::Standard)
}

/// Whether a symbol's version is one of the runtime's shared libraries: the
/// link that made the import found the name there, not in another library
/// that defines it too.
pub(crate) fn is_version(version: &str) -> bool {
    ["GLIBCXX_", "CXXABI_", "GCC_"]
        .iter()
        .any(|space| version.starts_with(space))
}

/// Whether the program may define a function of this name in the runtime's
/// place: an allocation function that is not the one a header defines.
fn is_replaceable(name: &str) -> bool {
    ["_Znw", "_Zna", "_Zdl", "_Zda"]
        .iter()
        .any(|family| name.starts_with(family))
        && !matches!(name, "_ZnwmPv" | "_ZnamPv" | "_ZdlPvS_" | "_ZdaPvS_")
}

/// The functions that end the program, and those that say how.
fn is_end(name: &str) -> bool {
    [
        "_ZSt9terminatev",
        "_ZSt10unexpectedv",
        "_ZN10__cxxabiv111__terminateE",
        "_ZN10__cxxabiv112__unexpectedE",
        "_ZSt13set_terminate",
        "_ZSt13get_terminate",
        "_ZSt14set_unexpected",
        "_ZSt14get_unexpected",
    ]
    .iter()
    .any(|known| name.starts_with(known))
}

/// Whether a function of this name is the runtime's only by its code, or by
/// the version an import asks for: the other names are reserved, and a
/// program or library that defines one has a copy of the runtime.
pub(crate) fn needs_body(name: &str) -> bool {
    is_replaceable(name) || is_end(name)
}

/// The code of the runtime's copies of those functions, as g++ 13 and 14
/// compile them, by name: bytes in hexadecimal, `<name>` for the distance to
/// a function or an object, `[name]` for that to an import slot that holds
/// one (with the opcode byte before the operand byte, which a linker changes
/// to take the address where the image defines the name itself), and `{`..`}`
/// for that to code that goes on as follows. In front of each an `endbr64`
/// may stand, and behind it anything: none runs past its end.
const BODIES: &[(&str, &str)] = &[
    ("_ZdlPv", "e9<free>"),
    ("_ZdlPvm", "e9<_ZdlPv>"),
    ("_ZdlPvm", "e9<free>"),
    ("_ZdlPvRKSt9nothrow_t", "e9<_ZdlPv>"),
    ("_ZdlPvSt11align_val_t", "e9<free>"),
    ("_ZdlPvmSt11align_val_t", "4889d6e9<_ZdlPvSt11align_val_t>"),
    (
        "_ZdlPvSt11align_val_tRKSt9nothrow_t",
        "e9<_ZdlPvSt11align_val_t>",
    ),
    ("_ZdaPv", "e9<_ZdlPv>"),
    ("_ZdaPvm", "e9<_ZdaPv>"),
    ("_ZdaPvRKSt9nothrow_t", "e9<_ZdaPv>"),
    ("_ZdaPvSt11align_val_t", "e9<_ZdlPvSt11align_val_t>"),
    ("_ZdaPvmSt11align_val_t", "4889d6e9<_ZdaPvSt11align_val_t>"),
    (
        "_ZdaPvSt11align_val_tRKSt9nothrow_t",
        "e9<_ZdaPvSt11align_val_t>",
    ),
    (
        "_Znwm",
        "55b8010000004889e5534883ec084885ff480f45c74889c34889dfe8<malloc>4885c07406488b5df8c9c3\
         e8<_ZSt15get_new_handlerv>4885c00f84{bf08000000e8<__cxa_allocate_exception>\
         48[8b15_ZNSt9bad_allocD1Ev]48[8b35_ZTISt9bad_alloc]4889c748[8b05_ZTVSt9bad_alloc]\
         4883c010488907e8<__cxa_throw>}ffd0ebdb",
    ),
    ("_Znam", "e9<_Znwm>"),
    ("_ZnamSt11align_val_t", "e9<_ZnwmSt11align_val_t>"),
    (
        "_ZSt9terminatev",
        "554889e5e8<_ZSt13get_terminatev>4889c7e8<_ZN10__cxxabiv111__terminateEPFvvE>",
    ),
    (
        "_ZSt10unexpectedv",
        "554889e5e8<_ZSt14get_unexpectedv>4889c7e8<_ZN10__cxxabiv112__unexpectedEPFvvE>",
    ),
    (
        "_ZN10__cxxabiv112__unexpectedEPFvvE",
        "554889e5ffd7e8<_ZSt9terminatev>",
    ),
    (
        "_ZSt13get_terminatev",
        "48[8b05_ZN10__cxxabiv119__terminate_handlerE]488b00c3",
    ),
    (
        "_ZSt14get_unexpectedv",
        "48[8b05_ZN10__cxxabiv120__unexpected_handlerE]488b00c3",
    ),
];

/// The addresses of an ELF image's functions that [`is_replaceable`] or
/// [`is_end`] names and whose code is that of a known copy.
pub(crate) fn known_bodies(image: &Image, index: &FunctionIndex) -> Vec<u64> {
    if image.info.format != "elf" || image.info.architecture != "x86_64" {
        return Vec::new();
    }
    let mut asked: Vec<(u64, &str)> = Vec::new();
    let mut names: HashMap<u64, Vec<&str>> = HashMap::new();
    for ordinal in 0..index.name_count() {
        let name = index.name(ordinal);
        if name.inferred_from.is_some() {
            continue;
        }
        if name.kind == NameKind::Function && (is_replaceable(name.name) || is_end(name.name)) {
            asked.push((name.address, name.name));
        }
        names.entry(name.address).or_default().push(name.name);
    }
    if asked.is_empty() {
        return Vec::new();
    }
    let code = Code {
        bytes: &|at, length| {
            let bytes = super::features::mapped_bytes(image, at, at.checked_add(length)?);
            (bytes.len() as u64 == length).then_some(bytes)
        },
        names,
        slots: image
            .elf_defined_slots(MAX_SLOTS)
            .into_iter()
            .map(|(slot, name, ..)| (slot, name))
            .chain(
                image
                    .elf_import_slot_versions(MAX_SLOTS)
                    .into_iter()
                    .map(|(slot, name, _)| (slot, name)),
            )
            .collect(),
    };
    let mut known: Vec<u64> = asked
        .into_iter()
        .filter(|(address, name)| {
            BODIES
                .iter()
                .any(|(of, body)| of == name && code.is(*address, body))
        })
        .map(|(address, _)| address)
        .collect();
    known.sort_unstable();
    known.dedup();
    known
}

const MAX_SLOTS: usize = 1 << 20;

/// The code of an image and what its tables call its addresses.
struct Code<'a> {
    bytes: &'a dyn Fn(u64, u64) -> Option<Vec<u8>>,
    names: HashMap<u64, Vec<&'a str>>,
    /// The names that bind the slots the loader fills.
    slots: HashMap<u64, String>,
}

impl Code<'_> {
    /// Whether the code at `address` is `body` (see [`BODIES`]).
    fn is(&self, address: u64, body: &str) -> bool {
        self.follow(self.past_landing(address), body).is_some()
    }

    fn past_landing(&self, address: u64) -> u64 {
        let landing =
            (self.bytes)(address, 4).is_some_and(|bytes| bytes == [0xf3, 0x0f, 0x1e, 0xfa]);
        address + if landing { 4 } else { 0 }
    }

    /// Where the rest of `body` starts once the code at `at` is what stands
    /// before it, up to its end or a closing brace.
    fn follow<'b>(&self, mut at: u64, mut body: &'b str) -> Option<&'b str> {
        while let Some(first) = body.chars().next() {
            match first {
                '}' => return Some(&body[1..]),
                '<' => {
                    let (name, rest) = body[1..].split_once('>')?;
                    self.goes_to(self.distance(at)?, name).then_some(())?;
                    (at, body) = (at + 4, rest);
                }
                '[' => {
                    let (inside, rest) = body[1..].split_once(']')?;
                    let (code, name) = inside.split_at_checked(4)?;
                    let code = u16::from_str_radix(code, 16).ok()?.to_be_bytes();
                    let found = (self.bytes)(at, 2)?;
                    let target = self.distance(at + 2)?;
                    let bound = match found[0] {
                        0x8d => self.is_named(target, name),
                        _ => found[0] == code[0] && self.slots.get(&target)? == name,
                    };
                    (found[1] == code[1] && bound).then_some(())?;
                    (at, body) = (at + 6, rest);
                }
                '{' => {
                    body = self.follow(self.distance(at)?, &body[1..])?;
                    at += 4;
                }
                _ => {
                    let byte = u8::from_str_radix(body.get(..2)?, 16).ok()?;
                    ((self.bytes)(at, 1)? == [byte]).then_some(())?;
                    (at, body) = (at + 1, &body[2..]);
                }
            }
        }
        Some(body)
    }

    /// The address the four bytes at `at` count to from behind them.
    fn distance(&self, at: u64) -> Option<u64> {
        let bytes = (self.bytes)(at, 4)?;
        let distance = i32::from_le_bytes(bytes.try_into().ok()?);
        (at + 4).checked_add_signed(distance.into())
    }

    fn is_named(&self, address: u64, name: &str) -> bool {
        self.names
            .get(&address)
            .is_some_and(|names| names.contains(&name))
    }

    /// Whether code at `address` is the function `name`, or goes to it
    /// through a slot of that name.
    fn goes_to(&self, address: u64, name: &str) -> bool {
        if self.is_named(address, name) {
            return true;
        }
        let mut at = self.past_landing(address);
        // The prefix a stub that branches through a slot may have.
        if (self.bytes)(at, 1).is_some_and(|byte| byte == [0xf2]) {
            at += 1;
        }
        (self.bytes)(at, 2).is_some_and(|bytes| bytes == [0xff, 0x25])
            && self
                .distance(at + 2)
                .and_then(|slot| self.slots.get(&slot))
                .is_some_and(|bound| bound == name)
    }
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

/// The functions a build's tables give a name that names no other address.
pub(crate) fn functions(index: &FunctionIndex) -> impl Iterator<Item = (&str, u64)> {
    let elf = index.header.format == "elf";
    let observed = if elf { observed(index) } else { HashMap::new() };
    observed.into_iter().filter_map(|(name, place)| {
        let (address, is_function) = place?;
        is_function.then_some((name, address))
    })
}

/// More bytes than a linker leaves between two functions to align the
/// second.
const MAX_PADDING: u64 = 64;

/// What an address of an image's code says of the functions beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    /// Of this library.
    Witness(Library),
    /// May be of one of these libraries, or the program's.
    Either(&'static [Library]),
    Program,
}

fn sort_of(names: &[&str], known_body: bool) -> Sort {
    // A linker that folds functions of one code may give the runtime's the
    // address of one of the program's.
    let replaced = names.iter().any(|name| is_replaceable(name)) && !known_body;
    let Some((first, others)) = names.split_first().filter(|_| !replaced) else {
        return Sort::Program;
    };
    let of = libraries(first);
    if of.is_empty() || others.iter().any(|name| libraries(name) != of) {
        Sort::Program
    } else if let Some(library) = names.iter().find_map(|name| witness(name)) {
        Sort::Witness(library)
    } else {
        Sort::Either(of)
    }
}

/// Whether the names of one address are all of one function: a complete
/// object's constructor or destructor is often the base object's too. Of
/// two functions folded into one, nothing says which the runtime's is.
fn is_one_function(names: &[&str]) -> bool {
    let of = |name: &str| {
        ["C", "D"].iter().fold(name.to_owned(), |name, kind| {
            name.replace(&format!("{kind}2E"), &format!("{kind}1E"))
        })
    };
    names
        .split_first()
        .is_some_and(|(first, others)| others.iter().all(|name| of(name) == of(first)))
}

/// The addresses of the functions of an ELF image that are proven to be the
/// runtime's by where they lie (see the head of this file). `bodies` are its
/// [`known_bodies`].
fn placed(index: &FunctionIndex, bodies: &[u64]) -> HashSet<u64> {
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
    let has_body = |address: &u64| bodies.binary_search(address).is_ok();
    for (address, names) in &named {
        sorts.insert(*address, sort_of(names, has_body(address)));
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
    sorts
        .iter()
        .zip(proven)
        .filter(|(_, proven)| *proven)
        .map(|((address, _), _)| *address)
        .filter(|address| {
            named.get(address).is_none_or(|names| {
                is_one_function(names)
                    && (has_body(address) || !names.iter().any(|name| is_end(name)))
            })
        })
        .collect()
}

/// The names of the runtime's functions and type information that the image
/// itself defines, with their addresses, where that is proven. `bodies` are
/// its [`known_bodies`].
pub(crate) fn definitions<'a>(index: &'a FunctionIndex, bodies: &[u64]) -> HashMap<&'a str, u64> {
    if index.header.format != "elf" {
        return HashMap::new();
    }
    let observed = observed(index);
    let functions = placed(index, bodies);
    let function = |name: &str| match observed.get(name) {
        Some(Some((address, true))) => functions.contains(address),
        _ => false,
    };
    observed
        .iter()
        .filter_map(|(name, place)| {
            let (address, is_function) = (*place)?;
            let proven = if is_function {
                is_claimed(name) && functions.contains(&address)
            } else {
                class_of(name)
                    .is_some_and(|class| destructors(class).iter().any(|name| function(name)))
            };
            proven.then_some((*name, address))
        })
        .collect()
}

/// Which functions of an image are the C++ runtime's or the standard
/// library's, for a list that counts them instead of naming each: those only
/// the library can define by their name (see
/// [`names::only_the_library_defines`]) or whose name is reserved to the
/// runtime, and those proven to be the runtime's by where they lie. An
/// instance of a class template of the library over its own types is the
/// library's code too, whichever unit has it. What a program may replace or
/// define itself (`operator new`, `__cxa_pure_virtual`) is the runtime's only
/// by that proof. Itanium names alone are read.
pub(crate) struct Own {
    placed: HashSet<u64>,
}

impl Own {
    pub fn new(index: &FunctionIndex, bodies: &[u64]) -> Self {
        Self {
            placed: if index.header.format == "elf" {
                placed(index, bodies)
            } else {
                HashSet::new()
            },
        }
    }

    pub fn has(&self, name: &str, address: u64) -> bool {
        const RESERVED: &[&str] = &["__cxa_", "__gxx_", "_Unwind_"];
        let whole = whole_name(name);
        self.placed.contains(&address)
            || names::only_the_library_defines(whole) && !needs_body(whole)
            || RESERVED.iter().any(|space| whole.starts_with(space))
                && whole != "__cxa_pure_virtual"
    }
}

/// Which functions, in the order of their addresses, have on either side a
/// witness of the same library with nothing but names of that library
/// between; a witness is its own.
fn runtime_run(sorts: &[Sort]) -> Vec<bool> {
    let reached = |order: &mut dyn Iterator<Item = usize>| {
        let mut seen = vec![None; sorts.len()];
        let mut run = None;
        for at in order {
            run = match sorts[at] {
                Sort::Witness(library) => Some(library),
                Sort::Either(of) => run.filter(|library| of.contains(library)),
                Sort::Program => None,
            };
            seen[at] = run;
        }
        seen
    };
    let before = reached(&mut (0..sorts.len()));
    let after = reached(&mut (0..sorts.len()).rev());
    let pairs = before.iter().zip(after);
    pairs
        .map(|(one, other)| one.is_some() && *one == other)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which functions at consecutive addresses are proven the runtime's. A
    /// `=` before a name says that its code is that of a known copy.
    fn proven(names: &[&str]) -> Vec<bool> {
        let sorts: Vec<Sort> = names
            .iter()
            .map(|name| match name.strip_prefix('=') {
                Some(name) => sort_of(&[name], true),
                None => sort_of(&[name], false),
            })
            .collect();
        runtime_run(&sorts)
    }

    #[test]
    fn a_definition_is_the_runtimes_only_between_two_of_its_own() {
        // The program's own, last of its functions or among them.
        assert_eq!(
            proven(&["main", "=_ZdlPv", "_ZNSt9exceptionD1Ev", "=_ZdaPv"]),
            [false, false, true, false]
        );
        assert_eq!(
            proven(&["_ZNSt9exceptionD1Ev", "f", "=_ZdlPv", "_ZNSt9exceptionD0Ev"]),
            [true, false, false, true]
        );
        // The archive's, with its neighbours.
        assert_eq!(
            proven(&[
                "main",
                "_ZNSt9bad_allocD1Ev",
                "=_ZdlPv",
                "=_ZdlPvm",
                "__cxa_guard_acquire",
                "_ZN9__gnu_cxx20recursive_init_errorD1Ev",
            ]),
            [false, true, true, true, true, true]
        );
        // Names a program may define tell nothing of each other.
        assert_eq!(
            proven(&["__cxa_throw", "=_ZdlPv", "__cxa_guard_acquire"]),
            [false; 3]
        );
    }

    #[test]
    fn a_name_that_a_program_may_have_is_never_the_runtimes() {
        assert!(CLAIMED.is_sorted(), "for the search");
        for name in [
            "__cxa_guard_acquire",
            "_ZNSt9exceptionD2Ev",
            "_ZNKSt9bad_alloc4whatEv",
            "_ZdlPv",
        ] {
            assert!(is_claimed(name) && in_spaces(name), "{name}");
        }
        // A specialisation for a type of the program's.
        let special = "_ZNKSt4hashI4MineEclERKS0_";
        assert!(!is_claimed(special) && !in_spaces(special));
        assert_eq!(
            proven(&["_ZNSt9bad_allocD1Ev", special, "_ZNKSt9bad_alloc4whatEv"]),
            [true, false, true]
        );
        // In a header, or for the program to define.
        for name in [
            "_ZNSt6vectorIiSaIiEE5clearEv",
            "_ZNSt9type_infoeqERKS_",
            "_ZnwmPv",
            "__cxa_pure_virtual",
        ] {
            assert!(!is_claimed(name), "{name}");
        }
    }

    #[test]
    fn what_a_program_may_replace_needs_the_runtimes_code_too() {
        // An object of the program's between two members of one archive.
        assert_eq!(
            proven(&["_ZNSt9bad_allocD1Ev", "_ZdaPv", "_ZNKSt9bad_alloc4whatEv"]),
            [true, false, true]
        );
        for name in ["_Znwm", "_ZnamRKSt9nothrow_t", "_ZdaPvmSt11align_val_t"] {
            assert!(is_replaceable(name), "{name}");
        }
        for name in ["__cxa_throw", "_ZNSt9exceptionD1Ev", "_ZnwmPv"] {
            assert!(!is_replaceable(name), "{name}");
        }
        for name in [
            "_ZSt9terminatev",
            "_ZSt13set_terminatePFvvE",
            "_ZN10__cxxabiv111__terminateEPFvvE",
        ] {
            assert!(is_end(name), "{name}");
        }
        assert!(needs_body("_ZdaPv") && needs_body("_ZSt9terminatev"));
        assert!(!needs_body("__cxa_guard_acquire"));
    }

    #[test]
    fn a_run_is_of_one_library() {
        let unwinder = UNWINDER_WITNESSES[0];
        assert_eq!(witness(unwinder), Some(Library::Unwinder));
        assert_eq!(witness("_ZNSt9bad_allocD1Ev"), Some(Library::Standard),);
        // Between the archives of two libraries anything may stand.
        assert_eq!(
            proven(&["_ZNSt9bad_allocD1Ev", "=_ZdaPv", unwinder]),
            [true, false, true]
        );
        assert_eq!(
            proven(&["_ZNSt9bad_allocD1Ev", "__cxa_guard_acquire", unwinder]),
            [true, false, true]
        );
        assert_eq!(
            proven(&[unwinder, "__cxa_guard_acquire", unwinder]),
            [true, false, true]
        );
        // A common prefix does not make a name the unwinder's.
        assert!(libraries("btree_reset").is_empty());
    }

    #[test]
    fn two_functions_folded_into_one_address_are_nobodys() {
        assert!(is_one_function(&[
            "_ZNSt9bad_allocD1Ev",
            "_ZNSt9bad_allocD2Ev"
        ]));
        assert!(!is_one_function(&[
            "_ZNSt9bad_allocD1Ev",
            "_ZNSt9exceptionD1Ev"
        ]));
        assert_eq!(
            sort_of(&["_ZNSt9bad_allocD1Ev", "_ZN4NodeD1Ev"], false),
            Sort::Program
        );
    }

    #[test]
    fn a_known_body_calls_what_the_runtimes_calls() {
        // jmp <0x1010>, at 0x1000; the same with a landing pad; a return.
        let code: &[(u64, &[u8])] = &[
            (0x1000, &[0xe9, 0x0b, 0, 0, 0]),
            (
                0x1010,
                &[0xf3, 0x0f, 0x1e, 0xfa, 0xe9, 0xe7, 0xff, 0xff, 0xff],
            ),
            (0x1020, &[0xc3]),
        ];
        let bytes = |at: u64, count: u64| {
            let (start, bytes) = code
                .iter()
                .find(|(start, bytes)| (*start..start + bytes.len() as u64).contains(&at))?;
            let from = (at - start) as usize;
            Some(bytes.get(from..from + count as usize)?.to_vec())
        };
        let names = |first: &'static str, second: &'static str| Code {
            bytes: &bytes,
            names: HashMap::from([(0x1000, vec![first]), (0x1010, vec![second])]),
            slots: HashMap::new(),
        };
        let code = names("_ZdlPvm", "_ZdlPv");
        assert!(code.is(0x1000, "e9<_ZdlPv>"));
        assert!(!code.is(0x1000, "e9<free>"));
        assert!(code.is(0x1010, "e9<_ZdlPvm>"));
        assert!(!code.is(0x1020, "e9<_ZdlPv>"));
        assert!(!names("_ZdlPvm", "mine").is(0x1000, "e9<_ZdlPv>"));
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
        assert_eq!(
            witness("_ZNK10__cxxabiv117__class_type_info10__do_catchEPKSt9type_infoPPvj"),
            Some(Library::Standard)
        );
        assert_eq!(witness("_ZN10__cxxabiv119__foreign_exceptionE"), None);
        assert_eq!(witness("_ZN10__cxxabiv1L7acquireEPl"), None);
    }
}
