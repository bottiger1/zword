//! Which imports are known not to return: an import's name says nothing
//! alone, as a program's own library may export a `terminate` that logs and
//! returns. It counts together with the library it is bound to, where that
//! library is a compiler's runtime or part of the system.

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

/// Whether the function `name` of the PE import library `library` does not
/// return.
pub(crate) fn pe_does_not_return(library: &str, name: &str) -> bool {
    if WINDOWS_NAMES.contains(&name) {
        return windows_system(library);
    }
    let library = library.to_ascii_lowercase();
    let library = library.as_str();
    // The API sets of the universal C runtime, and every name it had before.
    let msvc = matches!(
        library,
        "msvcrt.dll" | "msvcrtd.dll" | "crtdll.dll" | "ucrtbase.dll" | "ucrtbased.dll"
    ) || library.starts_with("api-ms-win-crt-")
        || versioned(library, "msvcr")
        || versioned(library, "msvcp")
        || versioned(library, "vcruntime");
    if msvc {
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
}
