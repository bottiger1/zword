//! Whether a mangled C++ name is made of nothing but names and types.
//!
//! A reader of the Itanium and the MSVC mangling that knows only what is on a
//! list: the names of namespaces, classes, enums and functions, constructors,
//! destructors and operators, builtin types, pointers, references and
//! functions of them, template arguments that are types, and references back
//! to one of these. Whatever else a compiler writes ends the reading, and so
//! does all that is left over behind the name: a number, a value or a length,
//! an expression, a scope in a function, a type without a name, a thunk, or a
//! form that is new. So a kind of node that nobody thought of is refused.
//!
//! A reference back is not looked up: what it refers to stands before it in
//! the same name, and has been read by the same rules.

/// How deep types and names may nest.
const MAX_DEPTH: usize = 48;

struct Reader<'a> {
    rest: &'a [u8],
    depth: usize,
}

/// Whether `name`, which starts with `_Z`, is made of listed parts alone.
pub(super) fn itanium(name: &str) -> bool {
    let mut reader = Reader::new(name);
    reader.take(b"_Z") && reader.function_name() && reader.types_to_the_end()
}

/// Whether `name`, which starts with `_ZN`, is that of a variable in scopes,
/// made of listed parts alone.
pub(super) fn itanium_variable(name: &str) -> bool {
    let mut reader = Reader::new(name);
    reader.take(b"_ZN") && reader.nested_name() && reader.rest.is_empty()
}

/// Whether `name` is that of a class in its type information, as GCC writes it
/// (`4Lamp`, `N4Util4LampE`), made of listed parts alone. A namespace without a
/// name has one of its own there, which every file uses.
pub(super) fn itanium_class(name: &str) -> bool {
    let mut reader = Reader::new(name);
    !name.contains("_GLOBAL__") && reader.function_name() && reader.rest.is_empty()
}

/// [`itanium_class`] for the name MSVC writes, `.?AVLamp@@`.
pub(super) fn msvc_class(name: &str) -> bool {
    let mut reader = Reader::new(name);
    reader.take(b".?A")
        && reader.take_one(b"UV")
        && reader.ms_identifier()
        && reader.ms_scopes()
        && reader.rest.is_empty()
}

/// Whether `name`, which starts with `?`, is made of listed parts alone.
pub(super) fn msvc(name: &str) -> bool {
    let mut reader = Reader::new(name);
    reader.take(b"?")
        && (if reader.take(b"?") {
            reader.ms_operator()
        } else {
            reader.ms_identifier()
        })
        && reader.ms_scopes()
        && reader.ms_function()
        && reader.rest.is_empty()
}

impl<'a> Reader<'a> {
    fn new(name: &'a str) -> Self {
        Self {
            rest: name.as_bytes(),
            depth: 0,
        }
    }

    fn peek(&self) -> u8 {
        self.rest.first().copied().unwrap_or(0)
    }

    fn take(&mut self, text: &[u8]) -> bool {
        let rest = self.rest.strip_prefix(text);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn take_one(&mut self, of: &[u8]) -> bool {
        let found = self.rest.first().is_some_and(|byte| of.contains(byte));
        if found {
            self.rest = &self.rest[1..];
        }
        found
    }

    /// One of the two-letter codes of a list.
    fn take_code(&mut self, codes: &[&[u8; 2]]) -> bool {
        codes.iter().any(|code| self.take(*code))
    }

    fn deeper(&mut self, read: impl FnOnce(&mut Self) -> bool) -> bool {
        if self.depth == MAX_DEPTH {
            return false;
        }
        self.depth += 1;
        let read = read(self);
        self.depth -= 1;
        read
    }

    // The Itanium mangling, as GCC writes it.

    /// The name of the function itself, or of a class or an enum.
    fn function_name(&mut self) -> bool {
        self.deeper(|reader| {
            if reader.take(b"N") {
                return reader.nested_name();
            }
            if reader.peek() == b'S' && !reader.rest.starts_with(b"St") {
                return reader.back_reference() && reader.maybe_arguments();
            }
            reader.take(b"St");
            reader.simple_name() && reader.maybe_arguments()
        })
    }

    /// `N`, already read, up to its `E`.
    fn nested_name(&mut self) -> bool {
        // Those of the member function: restrict, volatile, const; & and &&.
        self.take(b"V");
        self.take(b"K");
        self.take_one(b"RO");
        let first = self.take(b"St")
            || match self.peek() {
                b'S' => self.back_reference(),
                b'T' => self.parameter(),
                _ => self.simple_name(),
            };
        if !first {
            return false;
        }
        while !self.take(b"E") {
            let next = match self.peek() {
                b'I' => self.arguments(),
                _ => self.simple_name(),
            };
            if !next {
                return false;
            }
        }
        true
    }

    /// An identifier, a constructor, a destructor or an operator.
    fn simple_name(&mut self) -> bool {
        let named = match self.peek() {
            b'1'..=b'9' => self.identifier(),
            b'C' => self.take_code(&[b"C1", b"C2", b"C3"]),
            b'D' => self.take_code(&[b"D0", b"D1", b"D2"]),
            b'a'..=b'z' => self.operator(),
            _ => false,
        };
        // The one tag of the standard library; others hold what one likes.
        self.take(b"B5cxx11");
        named
    }

    fn identifier(&mut self) -> bool {
        let digits = self.rest.iter().take_while(|byte| byte.is_ascii_digit());
        let (digits, rest) = self.rest.split_at(digits.count());
        let length = std::str::from_utf8(digits)
            .ok()
            .and_then(|d| d.parse().ok());
        let Some((name, rest)) = length.and_then(|length: usize| rest.split_at_checked(length))
        else {
            return false;
        };
        self.rest = rest;
        is_identifier(name)
    }

    fn operator(&mut self) -> bool {
        if self.take(b"cv") {
            return self.a_type();
        }
        self.take_code(&[
            b"nw", b"na", b"dl", b"da", b"ps", b"ng", b"ad", b"de", b"co", b"pl", b"mi", b"ml",
            b"dv", b"rm", b"an", b"or", b"eo", b"aS", b"pL", b"mI", b"mL", b"dV", b"rM", b"aN",
            b"oR", b"eO", b"ls", b"rs", b"lS", b"rS", b"eq", b"ne", b"lt", b"gt", b"le", b"ge",
            b"ss", b"nt", b"aa", b"oo", b"pp", b"mm", b"cm", b"pm", b"pt", b"cl", b"ix",
        ])
    }

    fn maybe_arguments(&mut self) -> bool {
        self.peek() != b'I' || self.arguments()
    }

    /// Template arguments: types, and packs of them.
    fn arguments(&mut self) -> bool {
        self.deeper(|reader| {
            if !reader.take_one(b"IJ") {
                return false;
            }
            while !reader.take(b"E") {
                let read = match reader.peek() {
                    b'J' => reader.arguments(),
                    _ => reader.a_type(),
                };
                if !read {
                    return false;
                }
            }
            true
        })
    }

    /// `S_`, `S1A_` or the short name of a class of the standard library.
    fn back_reference(&mut self) -> bool {
        self.take(b"S")
            && (self.take_one(b"absiod") || {
                while self.take_one(b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ") {}
                self.take(b"_")
            })
    }

    /// `T_`, `T0_`: the template argument that stands at that place.
    fn parameter(&mut self) -> bool {
        self.take(b"T") && {
            while self.take_one(b"0123456789") {}
            self.take(b"_")
        }
    }

    /// The types of the parameters, and of what a template returns.
    fn types_to_the_end(&mut self) -> bool {
        while !self.rest.is_empty() {
            if !self.a_type() {
                return false;
            }
            if self.rest.is_empty() {
                return true;
            }
        }
        false
    }

    fn a_type(&mut self) -> bool {
        self.deeper(|reader| match reader.peek() {
            // `r` and `u`, restrict and what a vendor adds, are not listed.
            b'v' | b'w' | b'b' | b'c' | b'a' | b'h' | b's' | b't' | b'i' | b'j' | b'l' | b'm'
            | b'x' | b'y' | b'n' | b'o' | b'f' | b'd' | b'e' | b'g' | b'z' => {
                reader.rest = &reader.rest[1..];
                true
            }
            b'D' => reader.take_code(&[b"Di", b"Ds", b"Du", b"Dn"]),
            b'P' | b'R' | b'O' | b'K' | b'V' => {
                reader.rest = &reader.rest[1..];
                reader.a_type()
            }
            b'M' => reader.take(b"M") && reader.a_type() && reader.a_type(),
            b'F' => {
                let mut read = reader.take(b"F") && reader.a_type();
                while read && !reader.take(b"E") {
                    read = reader.a_type();
                }
                read
            }
            b'T' => reader.parameter() && reader.maybe_arguments(),
            b'N' | b'S' | b'1'..=b'9' => reader.function_name(),
            _ => false,
        })
    }

    // The mangling of MSVC for x64.

    fn ms_identifier(&mut self) -> bool {
        let Some(end) = self.rest.iter().position(|byte| *byte == b'@') else {
            return false;
        };
        let name = &self.rest[..end];
        self.rest = &self.rest[end + 1..];
        is_identifier(name)
    }

    /// What follows `??`: a constructor, a destructor or an operator.
    fn ms_operator(&mut self) -> bool {
        self.take_one(b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ")
            || self.take_code(&[
                b"_0", b"_1", b"_2", b"_3", b"_4", b"_5", b"_6", b"_U", b"_V",
            ])
    }

    /// The scopes around a name, innermost first, up to the `@` that ends
    /// them. A digit is one of the names before.
    fn ms_scopes(&mut self) -> bool {
        while !self.take(b"@") {
            if !self.take_one(b"0123456789") && !self.ms_identifier() {
                return false;
            }
        }
        true
    }

    fn ms_class_name(&mut self) -> bool {
        (self.take_one(b"0123456789") || self.ms_identifier()) && self.ms_scopes()
    }

    /// The kind of a function, its types and its end.
    fn ms_function(&mut self) -> bool {
        // Free, or a static member.
        let free = self.take_one(b"YCKS");
        // A member of an object: private, protected, public, and virtual.
        if !free && !(self.take_one(b"AIQEMU") && self.ms_this()) {
            return false;
        }
        self.ms_signature()
    }

    /// How a member function takes its object: `E` for 64 bits, & or &&, and
    /// const or volatile.
    fn ms_this(&mut self) -> bool {
        self.take(b"E");
        self.take_one(b"GH");
        self.take_one(b"ABCD")
    }

    /// The calling convention, the result, the parameters and `Z`.
    fn ms_signature(&mut self) -> bool {
        if !self.take_one(b"AEGIQ") {
            return false;
        }
        // Constructors and destructors have no result.
        if !self.take(b"@") {
            if self.take(b"?") && !self.take_one(b"AB") {
                return false;
            }
            if !self.ms_type() {
                return false;
            }
        }
        if self.take(b"X") {
            return self.take(b"Z");
        }
        loop {
            if !self.ms_type() {
                return false;
            }
            // The end of the list, or `...`.
            if self.take_one(b"@Z") {
                return self.take(b"Z");
            }
        }
    }

    fn ms_type(&mut self) -> bool {
        self.deeper(|reader| match reader.peek() {
            b'C'..=b'K' | b'M' | b'N' | b'O' | b'X' => {
                reader.rest = &reader.rest[1..];
                true
            }
            b'_' => reader.take_code(&[b"_J", b"_K", b"_N", b"_Q", b"_S", b"_U", b"_W"]),
            // A parameter before this one.
            b'0'..=b'9' => {
                reader.rest = &reader.rest[1..];
                true
            }
            b'T' | b'U' | b'V' => {
                reader.rest = &reader.rest[1..];
                reader.ms_class_name()
            }
            b'W' => reader.take(b"W4") && reader.ms_class_name(),
            b'A' | b'B' => {
                reader.rest = &reader.rest[1..];
                reader.ms_pointee()
            }
            b'P' | b'Q' | b'R' | b'S' => {
                reader.rest = &reader.rest[1..];
                if reader.take(b"6") {
                    return reader.ms_signature();
                }
                if reader.take(b"8") {
                    return reader.ms_class_name() && reader.ms_this() && reader.ms_signature();
                }
                reader.ms_pointee()
            }
            _ => false,
        })
    }

    /// What a pointer or reference leads to, const or volatile, or a member
    /// of a class.
    fn ms_pointee(&mut self) -> bool {
        self.take(b"E");
        if self.take_one(b"QRST") {
            return self.ms_class_name() && self.ms_type();
        }
        self.take_one(b"ABCD") && self.ms_type()
    }
}

fn is_identifier(name: &[u8]) -> bool {
    name.first().is_some_and(|byte| !byte.is_ascii_digit())
        && name
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

#[cfg(test)]
mod tests {
    use super::{itanium, itanium_class, msvc, msvc_class};
    use crate::demangle_display::demangle;

    #[test]
    fn names_of_listed_parts_are_read_to_the_end() {
        for name in [
            "_Z4areav",
            "_Z4areaP4Item",
            "_Z5applyR8Settingsii",
            "_Z6formatPKcz",
            "_ZN4Util5applyERK4Item",
            "_ZNK4Util4sizeEv",
            "_ZNKR4Util4sizeEv",
            "_ZN4UtilC1Ev",
            "_ZN4UtilC2ERKS_",
            "_ZN4UtilD0Ev",
            "_ZN4UtilaSERKS_",
            "_ZN4UtilixEm",
            "_ZN4UtilclEi",
            "_ZNK4UtilcvbEv",
            "_ZNK4UtilcvP4ItemEv",
            "_ZplRK4ItemS1_",
            "_Znwm",
            "_ZStlsRSoRK4Item",
            "_Z4keepPFvvE",
            "_Z4sortPiPFiPKiS1_E",
            "_Z4callM4UtilFivEPS_",
            "_Z3getM4Utili",
            "_Z3putI4ItemEvRT_i",
            "_Z4bothI4Item4UtilEvT_T0_",
            "_ZN4ListI5FieldE3L5EEv",
            "_ZN4ListIiE4pushEOi",
            "_ZNSt6vectorIiSaIiEE9push_backERKi",
            "_ZNSt3mapIiPKcSt4lessIiESaISt4pairIKiS1_EEEixERS5_",
            "_Z8add_hookPKcSt8functionIFvR8SettingsiEE",
            "_Z4packIJi4ItemEEvv",
            "_Z4packIJEEvv",
            "_Z4nameB5cxx11v",
            "_Z4showRKNSt7__cxx1112basic_stringIcSt11char_traitsIcESaIcEEE",
            "_ZN5Outer5InnerINS_4ItemEE3runEv",
        ] {
            assert!(itanium(name), "{name}");
            assert!(demangle(name).is_some(), "{name}");
        }
        for name in [
            "?area@@YAHXZ",
            "?area@@YAHPEAUItem@@@Z",
            "?format@@YAXPEBDZZ",
            "?apply@Util@@QEAAXAEBUItem@@@Z",
            "?size@Util@@QEBAHXZ",
            "?size@Util@@QEGBAHXZ",
            "?walk@Tree@@UEAAXH@Z",
            "?make@Util@@SAPEAU1@XZ",
            "??0Util@@QEAA@XZ",
            "??0Util@@QEAA@AEBU0@@Z",
            "??1Util@@UEAA@XZ",
            "??4Util@@QEAAAEAU0@AEBU0@@Z",
            "??BUtil@@QEBA_NXZ",
            "??2@YAPEAX_K@Z",
            "??_U@YAPEAX_K@Z",
            "?keep@@YAXP6AXXZ@Z",
            "?get@@YAHPEQUtil@@H@Z",
            "?call@@YAHP8Util@@EAAHXZPEAU1@@Z",
            "?find@store@@YA?AUItem@1@W4Field@1@@Z",
            "?twice@@YAXPEAUItem@@0@Z",
        ] {
            assert!(msvc(name), "{name}");
            assert!(demangle(name).is_some(), "{name}");
        }
    }

    #[test]
    fn a_class_in_no_file_of_its_own_has_a_listed_name() {
        for name in ["4Lamp", "N4Util4LampE", "4ListI4LampE", "St9exception"] {
            assert!(itanium_class(name), "{name}");
        }
        for name in [
            "N12_GLOBAL__N_14LampE",
            "Z4initvE4Lamp",
            "4ListILi3EE",
            "Z4initvEUlvE_",
            "4LampX",
        ] {
            assert!(!itanium_class(name), "{name}");
        }
        for name in [".?AVLamp@@", ".?AULamp@Util@@"] {
            assert!(msvc_class(name), "{name}");
        }
        for name in [
            ".?AVLamp@?A0x1234abcd@@",
            ".?AVLamp@?1??init@@YAXXZ@",
            ".?AV?$List@H@@",
            ".?AV<lambda_1>@@",
            ".?AW4Color@@",
        ] {
            assert!(!msvc_class(name), "{name}");
        }
    }

    #[test]
    fn a_part_that_is_not_listed_is_refused() {
        for (name, part) in [
            ("_Z9set_fieldIL5Field1EEvR8Settingsi", "an enumerator"),
            ("_Z3getILi3EEii", "a number"),
            ("_Z4backILin2EEiR8Settings", "a negative number"),
            ("_Z5pickbILb1EEiR8Settings", "a bool"),
            ("_Z6letterILc98EEiR8Settings", "a character"),
            ("_Z3viaILPi0EEiR8Settings", "a null pointer"),
            ("_Z4viaDILDn0EEvv", "nullptr"),
            ("_Z3sumIJLi1ELi2EEEiR8Settings", "a pack of numbers"),
            ("_Z7set_keyIXtl3KeyEEEvR8Settingsi", "a value of zeroes"),
            ("_Z7set_keyIXtl3KeyLi1EEEEvR8Settingsi", "a value"),
            ("_Z7put_anyITnDaL2Id1EEvR8Settingsi", "the type of a value"),
            ("_Z4callIXadL_Z4areavEEEvv", "an address"),
            ("_Z4callIL_Z4areavEEvv", "a function"),
            ("_Z3addIiEDTplfp_fp_ET_", "a decltype"),
            ("_Z3addIiEDaT_", "a deduced type"),
            ("_Z4sizeIiEvRAszT__i", "a length to compute"),
            ("_Z5clearRA5_i", "an array"),
            ("_Z4showIA6_cEvRKT_", "an array in an argument"),
            ("_Z3addDv4_fS_", "a vector"),
            ("_Z4packIJi4ItemEEvDpT_", "an expansion"),
            ("_ZN4SlotILi1EE3getER8Settings", "a class by a number"),
            ("_Z7throughI4SlotILi1EEEiR8Settings", "one as an argument"),
            ("_Z4bothI4SlotILi1EES1_EiR8Settings", "the same twice"),
            ("_ZN4ListIZ4initvEUlvE_E4pushEv", "a lambda"),
            ("_ZN3Set1aMUlR8SettingsiE_4_FUNES1_i", "a member's lambda"),
            ("_ZN6HolderUt_4pushEv", "a type without a name"),
            ("_ZZ4initvEN5Local3runEv", "a class in a function"),
            ("_ZZ4initvEN5Local3runEv_0", "its number"),
            ("_ZL4areav", "a static function"),
            ("_ZN4UtilB2v24areaEv", "a tag with a number"),
            ("_ZN4UtilCI14BaseEi", "an inherited constructor"),
            ("_Zli2_mm", "a literal operator"),
            ("_ZThn16_N4Tree4walkEv", "a thunk"),
            ("_ZTv0_n24_N4Tree4walkEv", "a virtual thunk"),
            ("_ZTV4Tree", "a table"),
            ("_ZTI4Tree", "a type's description"),
            ("_ZGVZ4initvE1x", "a guard"),
            ("_Z3addu6__int8", "a vendor's type"),
            ("_Z4copyPrv", "a vendor's qualifier"),
            ("_Z3addDF16_", "a type by its bits"),
            ("_Z4callPDoFvvE", "a noexcept function"),
            ("_Z3addQ4trueIiEvT_", "a constraint"),
            ("_Z4area", "data"),
            ("_Z4areav.part.0", "a copy"),
            ("_Z4areavE", "what is left over"),
            ("_ZN4areaE", "data in a scope"),
            ("_ZN4area", "an open scope"),
            ("_Z9areav", "a name too short"),
            ("_Z", "nothing"),
        ] {
            assert!(!itanium(name), "{part}: {name}");
        }
        for (name, part) in [
            ("?clear@@YAXAEAY04H@Z", "an array"),
            ("?clear@@YAXPEAY04H@Z", "a pointer to one"),
            ("?clear@@YAXAEAY134H@Z", "one of two dimensions"),
            ("?clear@@YAXAEAY0BA@H@Z", "a long one"),
            ("??$set_field@$00@@YAXAEAUSettings@@H@Z", "an enumerator"),
            ("??$put@H@@YAXH@Z", "a template"),
            ("?push@?$List@H@@QEAAXXZ", "a member of one"),
            ("?push@List@@QEAAX$$QEAH@Z", "a form with a $"),
            (
                "?run@Local@?1??init@@YAXXZ@QEAAXXZ",
                "a class in a function",
            ),
            ("?area@?A0x1234abcd@@YAHXZ", "a file's namespace"),
            ("?run@<lambda_1>@@QEAAXXZ", "a lambda"),
            ("?walk@Tree@@WBA@EAAXH@Z", "a thunk"),
            ("??_7Tree@@6B@", "a table"),
            ("??_GTree@@UEAAPEAXI@Z", "a destructor the compiler made"),
            ("??_FTree@@QEAAXXZ", "a constructor it made"),
            ("??__Etotal@@YAXXZ", "the start of a variable"),
            ("?total@@3HA", "data"),
            ("?area@@YAHXZ1", "what is left over"),
            ("?area@@YAHX_E", "noexcept"),
            ("?area", "an open name"),
            ("?", "nothing"),
        ] {
            assert!(!msvc(name), "{part}: {name}");
        }
        // Nested too deep to be read.
        assert!(!itanium(&format!("_Z4area{}i", "P".repeat(500))));
        assert!(!msvc(&format!("?area@@YAX{}H@Z", "PEA".repeat(300))));
    }
}
