//! Demangled C++ names for display (the diff's `demangle` option).
//!
//! A symbol name stays what identifies a function everywhere: pairing,
//! keys and lookups read the mangled name. The text here only sits beside
//! it. Names come from the binary and can be hostile, so parsing and
//! printing are bounded, a panic in a demangler is caught, and any failure
//! gives no text rather than a partial one.

/// Longest mangled name read; a longer one is not demangled.
const MAX_INPUT_BYTES: usize = 4096;
/// Longest demangled text given; printing stops past it and gives none.
const MAX_OUTPUT_BYTES: usize = 8192;
/// Recursion depth for parsing and printing an Itanium name.
const RECURSION_LIMIT: u32 = 64;

/// `name` demangled: an Itanium C++ name (`_Z`, or `__Z` as Mach-O spells
/// it) or an MSVC one (`?`), with an ELF `@plt` or `@version` suffix kept
/// after it. None when the name is no such name, does not demangle in
/// full within the bounds, or demangles to itself.
pub fn demangle(name: &str) -> Option<String> {
    if name.len() > MAX_INPUT_BYTES {
        return None;
    }
    let (body, suffix) = match name.find('@') {
        Some(at) if !name.starts_with('?') => name.split_at(at),
        _ => (name, ""),
    };
    let text = std::panic::catch_unwind(|| {
        if body.starts_with('?') {
            msvc(body)
        } else if let Some(mangled) = body
            .strip_prefix('_')
            .filter(|rest| rest.starts_with("_Z"))
            .or_else(|| body.starts_with("_Z").then_some(body))
        {
            itanium(mangled)
        } else {
            None
        }
    })
    .ok()
    .flatten()?;
    if text.is_empty() || text.len() > MAX_OUTPUT_BYTES || text == body {
        return None;
    }
    Some(format!("{text}{suffix}"))
}

/// A writer that fails once the text passes [`MAX_OUTPUT_BYTES`], so a
/// name whose text grows without bound stops early.
struct Bounded(String);

impl cpp_demangle::DemangleWrite for Bounded {
    fn write_string(&mut self, text: &str) -> std::fmt::Result {
        if self.0.len() + text.len() > MAX_OUTPUT_BYTES {
            return Err(std::fmt::Error);
        }
        self.0.push_str(text);
        Ok(())
    }
}

fn itanium(name: &str) -> Option<String> {
    let parse = cpp_demangle::ParseOptions::default().recursion_limit(RECURSION_LIMIT);
    let symbol = cpp_demangle::Symbol::new_with_options(name.as_bytes(), &parse).ok()?;
    let print = cpp_demangle::DemangleOptions::new().recursion_limit(RECURSION_LIMIT);
    let mut out = Bounded(String::new());
    symbol.structured_demangle(&mut out, &print).ok()?;
    Some(out.0)
}

/// A mangled name taken apart: the parts of an Itanium name by their kind, as
/// the parser calls them, and the text of an MSVC one. None when it is not
/// read in full.
pub(crate) fn parts_of_name(name: &str) -> Option<String> {
    demangle(name)?;
    if name.starts_with('?') {
        return demangle(name);
    }
    let mangled = if name.starts_with("__Z") {
        &name[1..]
    } else {
        name
    };
    let parse = cpp_demangle::ParseOptions::default().recursion_limit(RECURSION_LIMIT);
    let read = || cpp_demangle::Symbol::new_with_options(mangled.as_bytes(), &parse).ok();
    let symbol = std::panic::catch_unwind(read).ok()??;
    Some(format!("{symbol:?}"))
}

/// Stack for the MSVC demangler, which recurses as deep as a name nests
/// and has no depth limit of its own: enough for any name of at most
/// [`MAX_INPUT_BYTES`].
const MSVC_STACK_BYTES: usize = 256 * 1024 * 1024;

fn msvc(name: &str) -> Option<String> {
    // On a thread of its own, with a stack no name that is read can
    // exhaust; the stack is reserved, and only the pages used are touched.
    let name = name.to_owned();
    let text = std::thread::Builder::new()
        .stack_size(MSVC_STACK_BYTES)
        .spawn(move || msvc_demangler::demangle(&name, msvc_demangler::DemangleFlags::llvm()).ok())
        .ok()?
        .join()
        .ok()
        .flatten()?;
    (text.len() <= MAX_OUTPUT_BYTES).then_some(text)
}

/// The qualified names, with their template arguments and without types or
/// parameters, of the Microsoft-mangled `names`; None for a name that does
/// not decode, or that is no variable's or function's own (`??_C@`,
/// `??_R0`, a thunk, a virtual table: one class may have several).
pub fn msvc_names(names: &[String]) -> Vec<Option<String>> {
    use msvc_demangler::DemangleFlags;
    let count = names.len();
    let decode = |name: &String| {
        let made = ["??_C", "??_R", "??_7", "??_8", "??_9", "??_B"];
        if !name.starts_with('?')
            || made.iter().any(|prefix| name.starts_with(prefix))
            || name.len() > MAX_INPUT_BYTES
        {
            return None;
        }
        let parsed = msvc_demangler::parse(name).ok()?;
        if msvc_demangler::serialize(&parsed, DemangleFlags::llvm()).starts_with("[thunk]") {
            return None;
        }
        let text = msvc_demangler::serialize(&parsed, NAME_FLAGS);
        (!text.is_empty() && !text.contains('?') && text.len() <= MAX_OUTPUT_BYTES).then_some(text)
    };
    with_deep_stack(|| names.iter().map(decode).collect()).unwrap_or_else(|| vec![None; count])
}

/// A name alone, spelled as a PDB spells it.
pub(crate) const NAME_FLAGS: msvc_demangler::DemangleFlags = {
    use msvc_demangler::DemangleFlags;
    DemangleFlags::NAME_ONLY
        .union(DemangleFlags::NO_CLASS_TYPE)
        .union(DemangleFlags::NO_MS_KEYWORDS)
        .union(DemangleFlags::MS_TYPENAMES)
        .union(DemangleFlags::SPACE_BEFORE_POINTER)
};

/// What `read` gives on a thread with the stack [`msvc`] gives one name, for
/// any number of them; None where it panics or there is no thread.
pub(crate) fn with_deep_stack<T: Send>(read: impl FnOnce() -> T + Send) -> Option<T> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(MSVC_STACK_BYTES)
            .spawn_scoped(scope, read)
            .ok()?
            .join()
            .ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_public_symbols_are_names_and_nothing_more() {
        let names = [
            ("?total@@YAHH@Z", Some("total")),
            ("?origin@@3UPoint@@A", Some("origin")),
            ("?current@store@@3ULine@@A", Some("store::current")),
            ("??$scaled@$06@@YAHH@Z", Some("scaled<7>")),
            ("??_C@_03ABCDEFGH@abc@", None),
            ("??_7Dog@@6B@", None),
            ("?", None),
            ("total", None),
        ];
        let raw: Vec<String> = names.iter().map(|(raw, _)| (*raw).to_owned()).collect();
        let shown = msvc_names(&raw);
        let shown: Vec<Option<&str>> = shown.iter().map(Option::as_deref).collect();
        assert_eq!(shown, names.map(|(_, name)| name));
    }

    #[test]
    fn names_demangle_in_full_and_overloads_stay_apart() {
        assert_eq!(
            demangle("_ZN5space3fooEibc").as_deref(),
            Some("space::foo(int, bool, char)")
        );
        assert_ne!(demangle("_ZN5space3fooEi"), demangle("_ZN5space3fooEd"));
        assert_eq!(
            demangle("_ZN5space3fooEi@plt").as_deref(),
            Some("space::foo(int)@plt")
        );
        assert_eq!(
            demangle("_ZN5space3fooEi.cold").as_deref(),
            Some("space::foo(int) [clone .cold]")
        );
        assert_eq!(
            demangle("?f@@YAHH@Z").as_deref(),
            Some("int __cdecl f(int)")
        );
        // A name far longer than a row shows demangles in full.
        let long = format!("_ZN300{}3fooEi", "a".repeat(300));
        assert!(long.len() > 256);
        let text = demangle(&long).unwrap();
        assert!(text.ends_with("::foo(int)"), "{text}");
        assert_eq!(demangle("plain_c_name"), None);
        assert_eq!(demangle("main"), None);
    }

    #[test]
    fn hostile_names_give_no_text() {
        // Deep nesting past the recursion limit.
        let deep = format!("_Z1f{}i{}", "PFv".repeat(200), "E".repeat(200));
        assert_eq!(demangle(&deep), None);
        // A long chain of substitutions, each doubling the text.
        let mut chain = String::from("_Z1fIJ");
        chain.push_str("St4pairIiiE");
        for at in 0..40 {
            chain.push_str(&format!("St4pairIS{}_S{}_E", at, at));
        }
        chain.push_str("EEvv");
        let text = demangle(&chain);
        assert!(
            text.as_ref()
                .is_none_or(|text| text.len() <= MAX_OUTPUT_BYTES)
        );
        // Over-long input.
        assert_eq!(
            demangle(&format!("_Z{}", "a".repeat(MAX_INPUT_BYTES))),
            None
        );
        // MSVC names nested as deep as the input allows: no depth limit in
        // the demangler, so no stack it may exhaust.
        for unit in ["P6AX", "PAV?$a@", "?$b@"] {
            let deep = format!("?f@@YAX{}@Z", unit.repeat(MAX_INPUT_BYTES / unit.len() - 4));
            assert!(deep.len() <= MAX_INPUT_BYTES);
            let text = demangle(&deep);
            assert!(text.is_none_or(|text| !text.is_empty()), "{unit}");
        }
        // Malformed MSVC names.
        for name in [
            "?",
            "??",
            "?@",
            "?x@@YA",
            "??_7",
            "?f@@YAHH@Z@@@@",
            "??$f@$$$$$$$",
        ] {
            let text = demangle(name);
            assert!(text.is_none_or(|text| !text.is_empty()), "{name}");
        }
        // Malformed Itanium names.
        for name in ["_Z", "_ZN", "_ZNE", "_ZS_", "_Z1", "_ZN1aE1"] {
            assert_eq!(demangle(name), None, "{name}");
        }
    }
}
