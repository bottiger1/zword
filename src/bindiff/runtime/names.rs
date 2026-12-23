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
    let mut reader = Reader::of(allocates.unwrap_or(rest));
    let named = allocates.is_some() || reader.name().is_some();
    named && reader.types_until(None).is_some()
}

/// Classes and class templates of the library that a program has no cause to
/// specialise for the library's own types or those of the language. Those it
/// has (`hash`, `less`, `formatter`) are not here.
const CLASSES: &[&str] = &[
    "allocator",
    "allocator_traits",
    "any",
    "array",
    "atomic",
    "bad_alloc",
    "bad_array_new_length",
    "bad_cast",
    "bad_exception",
    "bad_function_call",
    "bad_typeid",
    "bad_weak_ptr",
    "basic_filebuf",
    "basic_fstream",
    "basic_ifstream",
    "basic_ios",
    "basic_iostream",
    "basic_istream",
    "basic_istringstream",
    "basic_ofstream",
    "basic_ostream",
    "basic_ostringstream",
    "basic_regex",
    "basic_streambuf",
    "basic_string",
    "basic_string_view",
    "basic_stringbuf",
    "basic_stringstream",
    "bitset",
    "condition_variable",
    "deque",
    "domain_error",
    "error_category",
    "error_code",
    "error_condition",
    "exception",
    "exception_ptr",
    "forward_list",
    "function",
    "invalid_argument",
    "ios_base",
    "length_error",
    "list",
    "locale",
    "logic_error",
    "map",
    "match_results",
    "mersenne_twister_engine",
    "move_iterator",
    "multimap",
    "multiset",
    "mutex",
    "optional",
    "out_of_range",
    "overflow_error",
    "pair",
    "priority_queue",
    "queue",
    "random_device",
    "range_error",
    "recursive_mutex",
    "regex_error",
    "regex_traits",
    "reverse_iterator",
    "runtime_error",
    "set",
    "shared_ptr",
    "stack",
    "system_error",
    "thread",
    "tuple",
    "type_info",
    "underflow_error",
    "unique_lock",
    "unique_ptr",
    "unordered_map",
    "unordered_multimap",
    "unordered_multiset",
    "unordered_set",
    "valarray",
    "variant",
    "vector",
    "weak_ptr",
];

/// Class templates the library has only for `char` and `wchar_t`: a program
/// may specialise them for another type (`std::ctype<unsigned short>`).
const OF_CHARACTERS: &[&str] = &[
    "char_traits",
    "codecvt",
    "codecvt_byname",
    "collate",
    "collate_byname",
    "ctype",
    "ctype_byname",
    "messages",
    "messages_byname",
    "money_get",
    "money_put",
    "moneypunct",
    "moneypunct_byname",
    "num_get",
    "num_put",
    "numpunct",
    "numpunct_byname",
    "time_get",
    "time_get_byname",
    "time_put",
    "time_put_byname",
];

/// Classes in `std::filesystem`.
const OF_FILES: &[&str] = &[
    "directory_entry",
    "directory_iterator",
    "file_status",
    "filesystem_error",
    "path",
    "recursive_directory_iterator",
];

/// Function templates the library declares, by the start of the name and
/// what it ends in behind the arguments, where every substitution is `S_`.
const FREE_TEMPLATES: &[(&str, &str)] = &[
    ("_ZSt4moveI", "EONSt16remove_referenceIT_E4typeEOS_"),
    ("_ZSt7forwardI", "EOT_RNSt16remove_referenceIS_E4typeE"),
    ("_ZSt9has_facetI", "EbRKSt6locale"),
    ("_ZSt9use_facetI", "ERKT_RKSt6locale"),
];

/// Whether `name` is an instance of one of [`FREE_TEMPLATES`].
fn is_free_template(name: &str) -> bool {
    FREE_TEMPLATES.iter().any(|(start, end)| {
        let Some(rest) = name.strip_prefix(start) else {
            return false;
        };
        let mut plain = String::new();
        let mut rest = rest;
        while let Some(at) = rest.find('S') {
            let (before, from) = rest.split_at(at + 1);
            plain.push_str(before);
            let digits = from
                .find(|letter: char| !(letter.is_ascii_digit() || letter.is_ascii_uppercase()))
                .unwrap_or(from.len());
            rest = match from.as_bytes().get(digits) {
                Some(b'_') => &from[digits..],
                _ => from,
            };
        }
        plain.push_str(rest);
        plain.ends_with(end)
    })
}

/// Functions the library's headers declare in no class, whole: a program may
/// give another signature of the name a body (`std::to_string` of a vector).
const FREE: &[&str] = &[
    "_ZSt10unexpectedv",
    "_ZSt13get_terminatev",
    "_ZSt13set_terminatePFvvE",
    "_ZSt14get_unexpectedv",
    "_ZSt14set_unexpectedPFvvE",
    "_ZSt15get_new_handlerv",
    "_ZSt15set_new_handlerPFvvE",
    "_ZSt18uncaught_exceptionv",
    "_ZSt19uncaught_exceptionsv",
    "_ZSt9terminatev",
    "_ZdaPvS_",
    "_ZdlPvS_",
    "_ZnamPv",
    "_ZnwmPv",
];

/// Whether only the library can define this function, by its name: one of
/// [`is_the_librarys`] that is a member of one of [`CLASSES`], has a name
/// reserved to it in a scope or as its own (`std::__detail`, `_M_insert`),
/// or is one of [`FREE`]. The others the program may have defined: g++
/// compiles its `std::operator<<(std::ostream&, std::vector<int> const&)`
/// and its `std::hash<std::pair<int, int>>` without a word.
pub(super) fn only_the_library_defines(name: &str) -> bool {
    if !is_the_librarys(name) {
        return false;
    }
    if FREE.binary_search(&name).is_ok() || is_free_template(name) {
        return true;
    }
    let rest = name.strip_prefix("_Z").unwrap_or(name);
    let mut reader = Reader::of(rest.strip_prefix("GTt").unwrap_or(rest));
    if reader.name().is_none() {
        return false;
    }
    let reserved =
        |part: &&[u8]| matches!(part, [b'_', b'_', ..]) || matches!(part, [b'_', b'A'..=b'Z', ..]);
    if reader.own.iter().any(|part| reserved(&part.as_slice())) {
        return true;
    }
    // The function's own name is no scope of it.
    let scopes = reader.own.len() - usize::from(reader.ends_in_name);
    let in_files = reader.own[..scopes]
        .iter()
        .any(|part| part.as_slice() == b"filesystem");
    reader.own[..scopes].iter().any(|part| {
        let Ok(part) = std::str::from_utf8(part) else {
            return false;
        };
        let of_characters = || {
            let class = format!("{}{part}I", part.len());
            name.split_once(&class)
                .is_some_and(|(_, rest)| rest.starts_with(['c', 'w']))
        };
        CLASSES.binary_search(&part).is_ok()
            || in_files && OF_FILES.contains(&part)
            || OF_CHARACTERS.contains(&part) && of_characters()
    })
}

struct Reader<'a> {
    rest: &'a [u8],
    depth: u32,
    /// The parts of the function's own name, without its types' and
    /// arguments', and whether the last is no constructor or operator.
    own: Vec<Vec<u8>>,
    ends_in_name: bool,
}

impl<'a> Reader<'a> {
    fn of(name: &'a str) -> Self {
        Self {
            rest: name.as_bytes(),
            depth: 0,
            own: Vec::new(),
            ends_in_name: false,
        }
    }

    /// Note a part of the name, unless it is of a type in it.
    fn note(&mut self, part: Option<&[u8]>) {
        if self.depth == 0 {
            self.ends_in_name = part.is_some();
            self.own.extend(part.map(<[u8]>::to_vec));
        }
    }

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
    fn source_name(&mut self) -> Option<&'a [u8]> {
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
                self.note(Some(scope));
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
            b't' | b'_' => {}
            b'a' => self.note(Some(b"allocator")),
            b'b' | b's' => self.note(Some(b"basic_string")),
            b'i' => self.note(Some(b"basic_istream")),
            b'o' => self.note(Some(b"basic_ostream")),
            b'd' => self.note(Some(b"basic_iostream")),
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
                let name = self.source_name()?;
                self.note(Some(name));
            }
            b'C' | b'D' => {
                self.note(None);
                self.next();
                self.next().filter(u8::is_ascii_digit)?;
            }
            // An operator. A literal's has a name, a conversion's a type.
            b'a'..=b'z' => {
                self.note(None);
                match [self.next()?, self.next()?] {
                    [b'l', b'i'] => {
                        self.source_name()?;
                    }
                    [b'c', b'v'] => self.a_type()?,
                    _ => {}
                }
            }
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
    fn a_program_may_define_what_the_library_has_no_part_in() {
        assert!(CLASSES.is_sorted() && FREE.is_sorted(), "for the search");
        for name in [
            // A member of a class template, a constructor, an operator.
            "_ZNSt6vectorIiSaIiEE17_M_realloc_insertIJRKiEEEvN9__gnu_cxx17__normal_iteratorIPiS1_EEDpOT_",
            "_ZNSt6vectorIiSaIiEE5clearEv",
            "_ZNSt6vectorIiSaIiEED1Ev",
            "_ZNSt6vectorIiSaIiEEaSERKS1_",
            "_ZNSs4findEPKcmm",
            "_ZNSo5writeEPKcl",
            "_ZNKSt9exception4whatEv",
            // Reserved names: a scope, a function.
            "_ZNSt8__detail9_Map_baseIiSt4pairIKiiESaIS3_ENS_10_Select1stESt8equal_toIiESt4hashIiEEixERS2_",
            "_ZSt16__introsort_loopIPilEvT_S1_T0_",
            "_ZN9__gnu_cxx27__verbose_terminate_handlerEv",
            "_ZSt9terminatev",
            "_ZnwmPv",
            // What it declares as a template, and has for char alone.
            "_ZSt4moveIRSt6vectorIiSaIiEEEONSt16remove_referenceIT_E4typeEOS5_",
            "_ZSt9use_facetISt5ctypeIcEERKT_RKSt6locale",
            "_ZNKSt5ctypeIcE8do_widenEc",
            "_ZNSt10filesystem7__cxx114pathD1Ev",
        ] {
            assert!(only_the_library_defines(name), "{name}");
        }
        for name in [
            // operator<<(std::ostream&, std::vector<int> const&)
            "_ZStlsRSoRKSt6vectorIiSaIiEE",
            // to_string[abi:cxx11](std::vector<int> const&)
            "_ZSt9to_stringB5cxx11RKSt6vectorIiSaIiEE",
            // operator<< <int>(std::ostream&, std::vector<int> const&)
            "_ZStlsIiERSoS0_RKSt6vectorIT_SaIS2_EE",
            // hash<std::pair<int, int>>, hash<std::vector<int>>
            "_ZNKSt4hashISt4pairIiiEEclERKS1_",
            "_ZNKSt4hashISt6vectorIiSaIiEEEclERKS2_",
            // A name of the library in the types alone, and as a function.
            "_ZSt4swapRSt6vectorIiSaIiEES2_",
            "_ZSt6vectorv",
            "_ZNKSt5ctypeItE8do_widenEc",
            "_ZSt4moveISt6vectorIiSaIiEEEvT_",
            "_ZNSt4path3runEv",
            // A class of the program's in std.
            "_ZNSt5shape3runEv",
            "_ZNSt4less4takeEN5space4MineE",
            "_ZN4Mine8_M_startEv",
            // Which a program may replace.
            "_Znwm",
        ] {
            assert!(!only_the_library_defines(name), "{name}");
        }
    }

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
