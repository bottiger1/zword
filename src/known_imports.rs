//! Which imports are known not to return: an import's name says nothing
//! alone, as a program's own library may export a `terminate` that logs and
//! returns. It counts together with the library it is bound to, where that
//! library is a compiler's runtime or part of the system. In an ELF image,
//! where any object may take the name's place, it counts only for names a
//! program may not define ([`elf_does_not_return`]).

/// Functions of the C runtime that do not return.
const C_NAMES: &[&str] = &[
    "exit",
    "_exit",
    "_Exit",
    "abort",
    "quick_exit",
    "longjmp",
    "_longjmp",
];

/// Functions of the Windows system libraries that do not return.
const WINDOWS_NAMES: &[&str] = &[
    "ExitProcess",
    "ExitThread",
    // Not FatalAppExitA/W: the SDK does not declare them noreturn and
    // documents a debug kernel that lets the caller continue.
    "FatalExit",
    "RaiseFailFastException",
    "RtlRaiseStatus",
    "RtlExitUserProcess",
    "RtlExitUserThread",
];

/// What only the Microsoft runtimes export, beside [`C_NAMES`].
const MSVC_NAMES: &[&str] = &[
    "terminate",
    "?terminate@@YAXXZ",
    "__std_terminate",
    "_CxxThrowException",
    "__ExceptionPtrRethrow",
    "_invoke_watson",
    "_invalid_parameter_noinfo_noreturn",
    "__report_rangecheckfailure",
    "__report_gsfailure",
    "_amsg_exit",
];

/// The Itanium C++ runtime: libstdc++, libsupc++ and libgcc, libc++abi and
/// libunwind.
fn itanium_runtime(name: &str) -> bool {
    matches!(
        name,
        "__cxa_throw"
            | "__cxa_rethrow"
            | "__cxa_bad_cast"
            | "__cxa_bad_typeid"
            | "__cxa_pure_virtual"
            | "__cxa_call_unexpected"
            | "__cxa_throw_bad_array_new_length"
            | "_Unwind_Resume"
            | "_ZSt9terminatev"
            | "_ZSt10unexpectedv"
    ) || (name.starts_with("_ZSt") && name.contains("__throw_"))
}

/// Whether the rest of a file name after `prefix` is a version (digits and
/// `_`, and the `d` of a debug build), as in `msvcr120d.dll`.
fn versioned(library: &str, prefix: &str) -> bool {
    library
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(".dll"))
        .is_some_and(|rest| {
            let rest = rest.strip_suffix('d').unwrap_or(rest);
            rest.starts_with(|first: char| first.is_ascii_digit())
                && rest.chars().all(|c| c.is_ascii_digit() || c == '_')
        })
}

/// Whether the PE import library `library` is one of the system's own:
/// kernel32, what it forwards to, and their API sets.
pub(crate) fn windows_system(library: &str) -> bool {
    let library = library.to_ascii_lowercase();
    matches!(
        library.as_str(),
        "kernel32.dll" | "kernelbase.dll" | "ntdll.dll" | "ntoskrnl.exe"
    ) || library.starts_with("api-ms-win-core-")
}

/// Whether `library`, in lower case, is a file of the Microsoft C runtime:
/// the API sets of the universal one, and every name it had before.
fn msvc_runtime(library: &str) -> bool {
    matches!(
        library,
        "msvcrt.dll" | "msvcrtd.dll" | "crtdll.dll" | "ucrtbase.dll" | "ucrtbased.dll"
    ) || library.starts_with("api-ms-win-crt-")
        || versioned(library, "msvcr")
        || versioned(library, "msvcp")
        || versioned(library, "vcruntime")
}

/// Whether the function `name` of the PE import library `library` does not
/// return.
pub(crate) fn pe_does_not_return(library: &str, name: &str) -> bool {
    if WINDOWS_NAMES.contains(&name) {
        return windows_system(library);
    }
    let library = library.to_ascii_lowercase();
    let library = library.as_str();
    if msvc_runtime(library) {
        return C_NAMES.contains(&name) || MSVC_NAMES.contains(&name);
    }
    match library {
        "libgcc_s_seh-1.dll"
        | "libgcc_s_dw2-1.dll"
        | "libgcc_s_sjlj-1.dll"
        | "libstdc++-6.dll"
        | "libc++.dll"
        | "libunwind.dll"
        | "cyggcc_s-seh-1.dll"
        | "cygstdc++-6.dll"
        | "msys-gcc_s-seh-1.dll"
        | "msys-stdc++-6.dll" => itanium_runtime(name),
        "libwinpthread-1.dll" => name == "pthread_exit",
        "libssp-0.dll" => matches!(name, "__stack_chk_fail" | "__chk_fail"),
        "cygwin1.dll" | "msys-2.0.dll" => {
            C_NAMES.contains(&name)
                || matches!(
                    name,
                    "pthread_exit" | "siglongjmp" | "__assert" | "__stack_chk_fail" | "__chk_fail"
                )
        }
        _ => false,
    }
}

/// Whether the function `name`, imported by an ELF image from `library`
/// with the symbol version `version`, does not return.
///
/// No version settles whose function runs: the loader binds a versioned
/// symbol to the first object that defines the name, also to a program whose
/// own `err` has no version and returns. So a name counts only when a program
/// may not define it: the names the C, C++ or POSIX standard reserves, or the
/// implementation's own. C 7.1.3 and C++ [reserved.names] reserve the
/// external names of the standard library and those that begin with an
/// underscore, POSIX (XSH 2.2.2) those of its interfaces, as `pthread_exit`
/// and `siglongjmp`. `err`, `errx`, `verr`, `verrx` and `error` are in none of
/// them, and a call of one keeps the code after it. The library and version
/// are asked for as well, as what a reserved name does is known for these
/// libraries only.
pub(crate) fn elf_does_not_return(library: &str, version: &str, name: &str) -> bool {
    if libc_version(library, version) {
        return C_NAMES.contains(&name)
            || matches!(
                name,
                "pthread_exit"
                    | "siglongjmp"
                    | "__longjmp_chk"
                    | "__stack_chk_fail"
                    | "__assert_fail"
                    | "__assert"
                    | "__assert2"
                    | "__assert_perror_fail"
                    | "__fortify_fail"
                    | "__chk_fail"
                    | "__libc_fatal"
            );
    }
    let runtime = ["GLIBCXX_", "CXXABI_"]
        .iter()
        .any(|prefix| version.starts_with(prefix))
        && ["libstdc++.so.", "libcxxrt.so."]
            .iter()
            .any(|prefix| library.starts_with(prefix))
        || version.starts_with("GCC_") && library.starts_with("libgcc_s.so.");
    runtime && itanium_runtime(name)
}

/// Whether an import named `name` is the system library's own function, so
/// that what is published about the name (its parameters) holds for it.
/// `library` is the file the image asks for it, `version` its ELF symbol
/// version, empty where it has none.
///
/// PE: `library` is an API set, or a library whose export list the prototype
/// database has, with `name` in it, or a file name of the Microsoft C
/// runtime. ELF: the version is one the C library gives and is asked of one
/// of its files. The linker found the name there; that no object loaded
/// before it defines the name differently is not checked.
pub(crate) fn system_function(format: &str, library: &str, version: &str, name: &str) -> bool {
    use crate::decompile::protos::{self, Family, MatchBasis};
    match format {
        "pe" => {
            msvc_runtime(&library.to_ascii_lowercase())
                || protos::lookup(Family::Windows, Some(library), name).is_some_and(|found| {
                    matches!(
                        found.basis,
                        MatchBasis::LibrarySymbol | MatchBasis::ApiSetSymbol
                    )
                })
        }
        "elf" => {
            libc_version(library, version)
                || version.starts_with("GLIBC_")
                    && [
                        "libm.so.6",
                        "libmvec.so.1",
                        "libdl.so.2",
                        "librt.so.1",
                        "libutil.so.1",
                        "libresolv.so.2",
                        "libanl.so.1",
                    ]
                    .contains(&library)
                || version.starts_with("FBSD_") && library == "libm.so.5"
                || version == "LIBC" && ["libm.so", "libdl.so"].contains(&library)
        }
        _ => false,
    }
}

/// Whether `version` of `library` is one the C library of a GNU, FreeBSD or
/// Android system gives its functions.
fn libc_version(library: &str, version: &str) -> bool {
    let named = |names: &[&str]| names.iter().any(|name| library.starts_with(name));
    version.starts_with("GLIBC_") && named(&["libc.so.6", "libpthread.so.0", "ld-linux", "ld64.so"])
        || version.starts_with("FBSD_") && named(&["libc.so.7", "libthr.so.3"])
        || version == "LIBC" && library == "libc.so"
}

/// Whether the function `name` (without the leading underscore of a C
/// symbol) of the Mach-O library `library`, the install name the two-level
/// namespace binds it to, does not return.
pub(crate) fn macho_does_not_return(library: &str, name: &str) -> bool {
    let Some(file) = library.strip_prefix("/usr/lib/") else {
        return false;
    };
    if file == "libSystem.B.dylib" || file.starts_with("system/libsystem_") {
        return C_NAMES.contains(&name)
            || itanium_runtime(name)
            || matches!(
                name,
                "pthread_exit"
                    | "siglongjmp"
                    | "err"
                    | "errx"
                    | "verr"
                    | "verrx"
                    | "__stack_chk_fail"
                    | "__assert_rtn"
                    | "__chk_fail"
            );
    }
    match file {
        "libc++.1.dylib"
        | "libc++abi.dylib"
        | "libstdc++.6.dylib"
        | "libgcc_s.1.dylib"
        | "system/libunwind.dylib" => itanium_runtime(name),
        "libobjc.A.dylib" => matches!(
            name,
            "objc_exception_throw" | "objc_exception_rethrow" | "objc_terminate"
        ),
        _ => false,
    }
}

/// Whether a function an ELF image defines under `name` does not return by
/// its name. A program may give its own function any name but those the
/// language keeps for its runtime: `exit` with external linkage is the C
/// library's, linked in, and a `static void quick_exit(int)` is not. Names of
/// another system (`ExitThread`) are a program's own here. A function whose
/// name says nothing is still found by the traversal of its code.
pub(crate) fn elf_definition_does_not_return(name: &str, local: bool) -> bool {
    let external = C_NAMES.contains(&name)
        || matches!(
            name,
            "pthread_exit" | "siglongjmp" | "rust_begin_unwind" | "rust_panic"
        );
    let reserved = name.starts_with("__")
        || (name.starts_with('_') && name.as_bytes().get(1).is_some_and(u8::is_ascii_uppercase));
    (reserved || name.contains('.') || (external && !local))
        && crate::analysis::is_noreturn_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_import_counts_with_the_library_that_defines_it() {
        for (library, name) in [
            ("KERNEL32.dll", "ExitProcess"),
            ("api-ms-win-core-processthreads-l1-1-0.dll", "ExitProcess"),
            ("ntdll.dll", "RtlRaiseStatus"),
            ("msvcrt.dll", "exit"),
            ("MSVCR120.dll", "?terminate@@YAXXZ"),
            ("msvcr90d.dll", "abort"),
            ("api-ms-win-crt-runtime-l1-1-0.dll", "terminate"),
            ("VCRUNTIME140.dll", "_CxxThrowException"),
            ("VCRUNTIME140_1D.dll", "__std_terminate"),
            ("libstdc++-6.dll", "_ZSt17__throw_bad_allocv"),
            ("libgcc_s_seh-1.dll", "_Unwind_Resume"),
        ] {
            assert!(pe_does_not_return(library, name), "{library} {name}");
        }
        for (library, name) in [
            ("engine.dll", "terminate"),
            ("engine.dll", "ExitProcess"),
            ("engine.dll", "abort"),
            ("msvcrtx.dll", "abort"),
            ("msvcr120x.dll", "abort"),
            ("vcruntime.dll", "abort"),
            // Each library, only what it defines.
            ("KERNEL32.dll", "terminate"),
            ("msvcrt.dll", "ExitProcess"),
            ("ucrtbase.dll", "err"),
            ("libstdc++-6.dll", "exit"),
        ] {
            assert!(!pe_does_not_return(library, name), "{library} {name}");
        }
    }

    #[test]
    fn an_elf_import_counts_by_a_name_no_program_may_define() {
        for (library, version, name) in [
            ("libc.so.6", "GLIBC_2.2.5", "abort"),
            ("libc.so.6", "GLIBC_2.4", "__stack_chk_fail"),
            ("libpthread.so.0", "GLIBC_2.2.5", "longjmp"),
            ("libc.so.6", "GLIBC_2.2.5", "_exit"),
            ("libc.so.6", "GLIBC_2.10", "quick_exit"),
            ("libpthread.so.0", "GLIBC_2.2.5", "pthread_exit"),
            ("libc.so.6", "GLIBC_2.2.5", "siglongjmp"),
            ("libstdc++.so.6", "CXXABI_1.3", "__cxa_throw"),
            (
                "libstdc++.so.6",
                "GLIBCXX_3.4",
                "_ZSt20__throw_length_errorPKc",
            ),
            ("libgcc_s.so.1", "GCC_3.0", "_Unwind_Resume"),
            ("libc.so", "LIBC", "abort"),
            ("libc.so.7", "FBSD_1.0", "exit"),
        ] {
            assert!(
                elf_does_not_return(library, version, name),
                "{library} {name}"
            );
        }
        for (library, version, name) in [
            // Not reserved: the program may define it, whatever the version.
            ("libc.so.6", "GLIBC_2.2.5", "err"),
            ("libc.so.6", "GLIBC_2.2.5", "errx"),
            ("libc.so.6", "GLIBC_2.2.5", "verr"),
            ("libc.so.6", "GLIBC_2.2.5", "verrx"),
            ("libc.so.6", "GLIBC_2.2.5", "error"),
            ("libc.so.6", "GLIBC_2.2.5", "error_at_line"),
            ("libc.so.7", "FBSD_1.0", "err"),
            // Reserved, but not a library whose functions are known.
            ("liblog.so", "", "abort"),
            ("liblog.so", "LOG_1.0", "abort"),
            ("liblog.so", "GLIBC_2.2.5", "abort"),
            ("libthreads.so", "", "pthread_exit"),
            ("libc.so.6", "LOG_1.0", "abort"),
            ("libc.so.6", "GLIBC_2.2.5", "terminate"),
            ("libc.so.6", "GLIBC_2.2.5", "printf"),
        ] {
            assert!(
                !elf_does_not_return(library, version, name),
                "{library} {name}"
            );
        }
    }

    #[test]
    fn a_function_is_the_systems_by_its_library_not_by_its_name() {
        for (format, library, version, name) in [
            ("elf", "libm.so.6", "GLIBC_2.2.5", "roundf"),
            ("elf", "libc.so.6", "GLIBC_2.2.5", "atoll"),
            ("elf", "libm.so.5", "FBSD_1.0", "roundf"),
            ("elf", "libm.so", "LIBC", "roundf"),
            ("pe", "api-ms-win-crt-math-l1-1-0.dll", "", "roundf"),
            ("pe", "ucrtbase.dll", "", "roundf"),
            ("pe", "MSVCR120.dll", "", "roundf"),
            ("pe", "KERNEL32.dll", "", "Sleep"),
            ("pe", "api-ms-win-core-synch-l1-2-0.dll", "", "Sleep"),
        ] {
            assert!(
                system_function(format, library, version, name),
                "{library} {name}"
            );
        }
        for (format, library, version, name) in [
            // No version: any library may have given it.
            ("elf", "", "", "roundf"),
            ("elf", "libm.so.6", "", "roundf"),
            // A library of the program's own.
            ("elf", "libown.so.1", "OWN_1", "roundf"),
            ("elf", "libown.so.1", "GLIBC_2.2.5", "roundf"),
            ("elf", "libm.so.6", "OWN_1", "roundf"),
            ("pe", "own.dll", "", "roundf"),
            ("pe", "own.dll", "", "atoll"),
            ("pe", "own.dll", "", "Sleep"),
            ("pe", "msvcrown.dll", "", "roundf"),
            ("pe", "libm.dll", "", "roundf"),
        ] {
            assert!(
                !system_function(format, library, version, name),
                "{library} {name}"
            );
        }
    }

    #[test]
    fn a_mach_o_import_counts_with_its_install_name() {
        assert!(macho_does_not_return("/usr/lib/libSystem.B.dylib", "abort"));
        assert!(macho_does_not_return(
            "/usr/lib/libc++abi.dylib",
            "__cxa_throw"
        ));
        assert!(!macho_does_not_return("@rpath/libSystem.B.dylib", "abort"));
        assert!(!macho_does_not_return("@rpath/liblog.dylib", "err"));
    }

    /// C 7.1.3: `exit` is reserved as an identifier with external linkage
    /// only; names with two underscores always.
    #[test]
    fn a_program_may_define_names_that_are_not_reserved() {
        for name in ["exit", "quick_exit", "pthread_exit"] {
            assert!(elf_definition_does_not_return(name, false), "{name}");
            assert!(!elf_definition_does_not_return(name, true), "{name}");
        }
        for name in ["__cxa_throw", "_Unwind_Resume", "runtime.throw"] {
            assert!(elf_definition_does_not_return(name, true), "{name}");
        }
        for name in ["ExitThread", "FatalExit", "err", "terminate", "_exit_hook"] {
            assert!(!elf_definition_does_not_return(name, false), "{name}");
        }
    }
}
