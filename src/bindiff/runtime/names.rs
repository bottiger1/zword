//! Whether a mangled name (Itanium C++ ABI) names nothing of a program's:
//! every part of it, its scopes, the arguments of its templates and the
//! types of its parameters, is of the C++ library or built into the
//! language.
//!
//! A program may specialise a template of the library for its own types
//! (`std::hash<Mine>`). What this reader does not know may be such a name.
//! The converse is not said: any unit that uses an instance over other types
//! (`std::vector<int>`) or an inline function has a copy of it.

/// The deepest nesting that is read.
const MAX_DEPTH: u32 = 64;

/// Whether nothing in the name of this function is a program's.
pub(super) fn is_the_librarys(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("_Z") else {
        return false;
    };
    // The clone for transactions, and an allocation function, whose name
    // has no scope.
    let rest = rest.strip_prefix("GTt").unwrap_or(rest);
    let allocates = ["nw", "na", "dl", "da"]
        .iter()
        .find_map(|operator| rest.strip_prefix(operator));
    let mut reader = Reader {
        rest: allocates.unwrap_or(rest).as_bytes(),
        depth: 0,
    };
    let named = allocates.is_some() || reader.name().is_some();
    named && reader.types_until(None).is_some()
}

struct Reader<'a> {
    rest: &'a [u8],
    depth: u32,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.rest.first().copied()
    }

    fn next(&mut self) -> Option<u8> {
        let (first, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(*first)
    }

    fn takes(&mut self, wanted: &str) -> bool {
        let rest = self.rest.strip_prefix(wanted.as_bytes());
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    /// `<length><name>`.
    fn source_name(&mut self) -> Option<&[u8]> {
        let mut length = 0_usize;
        while let Some(digit) = self.peek().filter(u8::is_ascii_digit) {
            length = length.checked_mul(10)?.checked_add((digit - b'0').into())?;
            self.next();
        }
        let (name, rest) = self.rest.split_at_checked(length)?;
        self.rest = rest;
        (!name.is_empty()).then_some(name)
    }

    /// The rest of a number or a sequence number, and what ends it.
    fn until_underscore(&mut self) -> Option<()> {
        while self.next()? != b'_' {}
        Some(())
    }

    /// The name of a function or a type: in a scope of the library's.
    fn name(&mut self) -> Option<()> {
        if self.takes("St") {
            self.part()?;
            return self.arguments();
        }
        if !self.takes("N") {
            return None;
        }
        while matches!(self.peek()?, b'r' | b'V' | b'K' | b'R' | b'O') {
            self.next();
        }
        match self.peek()? {
            b'S' => {
                self.next();
                self.known_scope()?;
            }
            _ => {
                let scope = self.source_name()?;
                [&b"__gnu_cxx"[..], b"__cxxabiv1"]
                    .contains(&scope)
                    .then_some(())?;
            }
        }
        self.arguments()?;
        while !self.takes("E") {
            self.part()?;
            self.arguments()?;
        }
        Some(())
    }

    /// Behind an `S`: `std`, one of its strings and streams, or a scope or
    /// type that was read before.
    fn known_scope(&mut self) -> Option<()> {
        match self.next()? {
            b't' | b'a' | b'b' | b's' | b'i' | b'o' | b'd' | b'_' => {}
            b'0'..=b'9' | b'A'..=b'Z' => self.until_underscore()?,
            _ => return None,
        }
        Some(())
    }

    /// One part of a name, in a scope that was read.
    fn part(&mut self) -> Option<()> {
        self.takes("L");
        match self.peek()? {
            b'0'..=b'9' => {
                self.source_name()?;
            }
            b'C' | b'D' => {
                self.next();
                self.next().filter(u8::is_ascii_digit)?;
            }
            // An operator. A literal's has a name, a conversion's a type.
            b'a'..=b'z' => match [self.next()?, self.next()?] {
                [b'l', b'i'] => {
                    self.source_name()?;
                }
                [b'c', b'v'] => self.a_type()?,
                _ => {}
            },
            _ => return None,
        }
        while self.takes("B") {
            self.source_name()?;
        }
        Some(())
    }

    /// The arguments of a template, where there are any.
    fn arguments(&mut self) -> Option<()> {
        if !self.takes("I") {
            return Some(());
        }
        while !self.takes("E") {
            if self.takes("L") {
                self.a_type()?;
                while self.next()? != b'E' {}
            } else if self.takes("J") {
                self.types_until(Some("E"))?;
            } else {
                self.a_type()?;
            }
        }
        Some(())
    }

    /// Types up to `end`, or to the end of the name.
    fn types_until(&mut self, end: Option<&str>) -> Option<()> {
        loop {
            match end {
                Some(end) if self.takes(end) => return Some(()),
                None if self.rest.is_empty() => return Some(()),
                _ => self.a_type()?,
            }
        }
    }

    fn a_type(&mut self) -> Option<()> {
        self.depth += 1;
        (self.depth <= MAX_DEPTH).then_some(())?;
        while matches!(self.peek()?, b'P' | b'R' | b'O' | b'K' | b'V' | b'r') {
            self.next();
        }
        match self.peek()? {
            b'N' => self.name()?,
            b'S' if self.rest.get(1) == Some(&b't') => self.name()?,
            b'S' => {
                self.next();
                self.known_scope()?;
                self.arguments()?;
            }
            b'F' => {
                self.next();
                self.types_until(Some("E"))?;
            }
            b'A' => {
                self.next();
                self.until_underscore()?;
                self.a_type()?;
            }
            b'M' => {
                self.next();
                self.a_type()?;
                self.a_type()?;
            }
            b'T' => {
                self.next();
                self.until_underscore()?;
            }
            b'D' => {
                self.next();
                match self.next()? {
                    b'p' => self.a_type()?,
                    b'a' | b'c' | b'd' | b'e' | b'f' | b'h' | b'i' | b'n' | b's' | b'u' => {}
                    _ => return None,
                }
            }
            // Of the types with no scope only the unwinder's are not the
            // program's.
            b'0'..=b'9' => self.source_name()?.starts_with(b"_Unwind_").then_some(())?,
            b'a'..=b'z' if self.peek() != Some(b'u') => {
                self.next();
            }
            _ => return None,
        }
        self.depth -= 1;
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_the_librarys_only_with_all_its_parts() {
        for name in [
            "_ZSt9terminatev",
            "_ZSt15set_new_handlerPFvvE",
            "_ZNSt9exceptionD1Ev",
            "_ZNKSt9type_info10__do_catchEPKS_PPvj",
            "_ZNKSt9type_infoeqERKS_",
            "_ZN10__cxxabiv119__terminate_handlerE",
            "_ZNK10__cxxabiv117__class_type_info10__do_catchEPKSt9type_infoPPvj",
            "_ZN10__cxxabiv1L19__gxx_caught_objectEP17_Unwind_Exception",
            "_ZN9__gnu_cxx27__verbose_terminate_handlerEv",
            "_ZNSt13runtime_errorC1ERKNSt7__cxx1112basic_stringIcSt11char_traitsIcESaIcEEE",
            "_ZNSt6locale5facet15_S_get_c_localeEv",
            "_ZSt24__throw_out_of_range_fmtPKcz",
            "_ZGTtNSt9exceptionD1Ev",
            "_ZdlPvSt11align_val_t",
            "_ZN10__cxxabiv112_GLOBAL__N_114adjust_pointerIvEEPKT_PKvl",
            // std::vector<int>, std::string: but any unit may have a copy.
            "_ZNSt6vectorIiSaIiEE17_M_realloc_insertIJRKiEEEvN9__gnu_cxx17__normal_iteratorIPiS1_EEDpOT_",
            "_ZNSs4findEPKcmm",
            "_ZNSt7__cxx1112basic_stringIcSt11char_traitsIcESaIcEE4findEcm",
            "_ZSt4swapIiEvRT_S1_",
        ] {
            assert!(is_the_librarys(name), "{name}");
        }
        for name in [
            // std::hash<Mine>::operator()(Mine const&) const
            "_ZNKSt4hashI4MineEclERKS0_",
            // std::swap(Mine&, Mine&), std::less<void>::f(space::Mine)
            "_ZSt4swapR4MineS0_",
            "_ZNSt4less4takeEN5space4MineE",
            "_ZN5space9exceptionD1Ev",
            "_ZN4Mine3runEv",
            "_Znwm4Mine",
            "_ZN10__cxxabiv112_GLOBAL__N_114adjust_pointerI4MineEEPKT_PKvl",
            "_ZSt",
            "_ZNSt9exception",
            "",
        ] {
            assert!(!is_the_librarys(name), "{name}");
        }
        let deep = format!("_ZSt1f{}v", "PFvM".repeat(5000));
        assert!(!is_the_librarys(&deep));
    }
}
