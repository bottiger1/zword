//! Values of one byte: what a `bool` function returns, and conversions to
//! `uint8_t` of what is one byte already.

use super::*;

/// A structure the shown header returns in one register.
pub(super) struct StructResult {
    /// Its type, as the header names it.
    spelled: String,
    size: u64,
    /// In RAX, not in XMM0.
    in_rax: bool,
}

/// The System V classes of the parts of one eightbyte.
#[derive(Default)]
struct Classes {
    integer: bool,
    sse: bool,
}

/// The variables every declaration among `lines` gives the type `bool` or
/// `uint8_t`: `bool v1, v2;`, `uint8_t v3 = f();`.
pub(super) fn byte_vars<'l>(lines: impl Iterator<Item = &'l str>) -> HashSet<String> {
    let mut one = HashSet::new();
    let mut other = HashSet::new();
    for line in lines {
        let Some((spelling, names)) = line
            .trim()
            .strip_suffix(';')
            .and_then(|declaration| declaration.split_once(' '))
            .filter(|(spelling, _)| !matches!(*spelling, "return" | "goto"))
        else {
            continue;
        };
        let names = names.split_once(" = ").map_or(names, |(name, _)| name);
        for name in names.split(", ") {
            // `struct s *v1`, `float *v1`: the last word names it.
            let name = name.rsplit([' ', '*']).next().unwrap_or(name);
            if is_identifier(name) {
                if matches!(spelling, "bool" | "uint8_t") {
                    one.insert(name.to_owned());
                } else {
                    other.insert(name.to_owned());
                }
            }
        }
    }
    one.retain(|name| !other.contains(name));
    one
}

/// Whether `text` is all a value converted to one byte: `(uint8_t)f(a, b)`,
/// not `(uint8_t)a + b`.
pub(super) fn converted(text: &str) -> bool {
    let Some(code) = operand::code(text) else {
        return false;
    };
    let mut depth = 0usize;
    ["(uint8_t)", "(int8_t)", "(bool)", "(_Bool)"]
        .iter()
        .any(|cast| code.starts_with(cast))
        && code.trim_end().bytes().all(|byte| {
            match byte {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth != 0 || byte != b' '
        })
}

/// Whether `text` is a comparison or a logical operation in parentheses,
/// which is 0 or 1: `(v1 > 2)`, `(v1 == 0 && v2 != 3)`. Not `(v1 == 2 & v3)`,
/// whose value is the `&`'s, nor one with a conditional, a comma or an
/// assignment.
pub(super) fn truth(text: &str) -> bool {
    let Some(code) = operand::code(text) else {
        return false;
    };
    if !code.starts_with('(')
        || operand::enclosing(&code, 1, 1) != Ok(Some((0, code.len().saturating_sub(1))))
    {
        return false;
    }
    let mut depth = 0usize;
    let mut found = false;
    for word in code[1..code.len() - 1].split(' ') {
        if depth == 0 {
            match word {
                "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" => found = true,
                "?" | ":" | "=" | "|" | "&" | "^" => return false,
                _ if word.ends_with([',', '=']) => return false,
                _ => {}
            }
        }
        for byte in word.bytes() {
            match byte {
                b'(' | b'[' => depth += 1,
                b')' | b']' => match depth.checked_sub(1) {
                    Some(less) => depth = less,
                    None => return false,
                },
                b',' if depth == 0 => return false,
                _ => {}
            }
        }
    }
    found && depth == 0
}

impl Context<'_> {
    /// Leaves out what stands above the low byte of the value at `at..semi` of
    /// `text`, `(v1 & 0xffffffffffffff00) | ` of `(v1 & 0xffffffffffffff00) | v2`;
    /// its length.
    pub(super) fn above_low_byte(
        &self,
        text: &str,
        (at, semi): (usize, usize),
        edits: &mut Vec<LineEdit>,
    ) -> usize {
        let from = self.low_byte(&text[at..semi]).from;
        if from > 0 && own::replace(edits, text, at, at + from, String::new(), "return") {
            from
        } else {
            0
        }
    }

    /// `return ((uint64_t)&table & 0xffffffffffffff00) | 0x41;` in a function
    /// that returns one byte is `return 0x41;`: `return` converts to the
    /// type of the function. The same with a word in one that returns two.
    /// What is left out has no load: the code reads there, and the source may
    /// (`(void)*status;`).
    pub(super) fn narrow_return(&self, text: &str, edits: &mut Vec<LineEdit>) {
        let Some(size @ (1 | 2)) = self.integer_result else {
            return;
        };
        let Some(mut at) = super::returned(text) else {
            return;
        };
        if text[at..].starts_with("/*?*/ ") {
            at += "/*?*/ ".len();
        }
        let Some(semi) = text.trim_end().strip_suffix(';').map(str::len) else {
            return;
        };
        if semi <= at {
            return;
        }
        if size == 1 {
            self.above_low_byte(text, (at, semi), edits);
        } else if let Some(low) = self.low_word(&text[at..semi]) {
            own::replace(edits, text, at, semi - low.len(), String::new(), "return");
        }
    }

    /// Whether `value` is one byte by what the text says: a comparison, or a
    /// variable it declares `bool` or `uint8_t`.
    pub(super) fn is_byte(&self, value: &str) -> bool {
        if truth(value) {
            return true;
        }
        // The variable shown by that name, where only one is.
        let mut shown = self
            .vars
            .keys()
            .filter(|ident| self.display(ident) == value);
        let ident = match (shown.next(), shown.next()) {
            (Some(ident), None) => ident.as_str(),
            (None, _) if !self.vars.contains_key(value) => value,
            _ => return false,
        };
        self.byte_vars.contains(ident) && !self.retyped.contains_key(ident)
    }

    /// `return /*?*/ v1;` says that zword does not know whether the function
    /// returns anything. Where a PDB gives the function's prototype, it
    /// does: MSVC keeps a result no caller reads, with link-time code
    /// generation too (g++ makes a clone without it, which has no
    /// prototype here). The mark stays where the value is what a function
    /// that returns nothing left.
    pub(super) fn proven_return(
        &self,
        line: &SourceLine,
        signature: &Signature,
        edits: &mut Vec<LineEdit>,
    ) {
        const MARK: &str = "/*?*/ ";
        let text = line.text.as_str();
        let register = self.integer_result(signature).is_some()
            || matches!(self.abi.name, "sysv-x86_64" | "win64")
                && signature
                    .ret
                    .as_ref()
                    .is_some_and(|ret| matches!(self.strip(ret), Ty::Pointer { .. }));
        if !self.stated_result || !register {
            return;
        }
        let Some(at) = returned(text) else {
            return;
        };
        let Some(value) = text[at..].strip_prefix(MARK) else {
            return;
        };
        // The note of another register, or of a number XMM0 holds.
        if value.starts_with("/*")
            || line.tokens.iter().filter_map(called).any(|callee| {
                self.callee_signature(callee)
                    .is_some_and(|signature| self.gives_nothing(&signature))
            })
        {
            return;
        }
        own::replace(edits, text, at, at + MARK.len(), String::new(), "return");
    }

    /// The structure or union of 4 or 8 bytes `signature` returns in one
    /// register, as the header names it: System V alone, and only where the
    /// class of its eightbyte is known.
    pub(super) fn struct_result(&self, signature: &Signature) -> Option<StructResult> {
        if self.abi.name != "sysv-x86_64" || self.hidden_return(signature) != Ok(None) {
            return None;
        }
        let ret = signature.ret.as_ref()?;
        self.aggregate(ret)?;
        let size = self.size_of(ret).filter(|size| matches!(size, 4 | 8))?;
        let mut classes = Classes::default();
        self.classify(ret, 0, &mut classes, 0)?;
        if !classes.integer && !classes.sse {
            return None;
        }
        let spelled = c::render(ret, "");
        (!spelled.contains(['(', '[', '*'])).then(|| StructResult {
            spelled: spelled.trim().to_owned(),
            size,
            in_rax: classes.integer,
        })
    }

    /// Adds the System V classes of what `ty`, `offset` bytes into an
    /// eightbyte, has there: bases, members and those of unions, at any depth.
    /// One INTEGER makes the eightbyte INTEGER, `float`s and `double`s alone
    /// make it SSE. None where a part is of no known class: a type that is
    /// not read whole, a member that is not aligned (the object is then passed
    /// in memory), and an array of integers, as which the types also hold a
    /// vector such as `__m64`, which is SSE.
    fn classify(&self, ty: &Ty, offset: u64, classes: &mut Classes, depth: usize) -> Option<()> {
        if depth > 16 {
            return None;
        }
        let stripped = self.strip(ty);
        let aligned = |size: u64| size > 0 && offset.is_multiple_of(size);
        match &stripped {
            Ty::Base { encoding, size, .. } if aligned(u64::from(*size)) && *size <= 8 => {
                match encoding {
                    Encoding::Other => return None,
                    Encoding::Float => classes.sse = true,
                    _ => classes.integer = true,
                }
            }
            Ty::Pointer { size, .. } if aligned(u64::from(*size)) => classes.integer = true,
            Ty::Named {
                kind: DefKind::Enum,
                ..
            } if aligned(self.size_of(&stripped)?) => classes.integer = true,
            Ty::Array {
                of,
                count: Some(count @ 1..=8),
            } => {
                let element = self.strip(of);
                if matches!(&element, Ty::Base { encoding, .. } if *encoding != Encoding::Float) {
                    return None;
                }
                let size = self.size_of(&element)?;
                for index in 0..*count {
                    self.classify(&element, offset + index * size, classes, depth + 1)?;
                }
            }
            Ty::Named {
                kind: DefKind::Struct | DefKind::Union,
                name,
            } if !name.starts_with("__m") => {
                let def = self.aggregate(&stripped)?;
                if def.declaration_only || def.fields.is_empty() && def.size? > 1 {
                    return None;
                }
                for field in &def.fields {
                    if field.bits.is_some() {
                        match self.strip(&field.ty) {
                            Ty::Base { encoding, .. }
                                if !matches!(encoding, Encoding::Float | Encoding::Other) => {}
                            Ty::Named {
                                kind: DefKind::Enum,
                                ..
                            } => {}
                            _ => return None,
                        }
                        classes.integer = true;
                        continue;
                    }
                    self.classify(&field.ty, offset + field.offset, classes, depth + 1)?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// What `code[from..to]` of the text shown is: an integer, or a number.
    fn shown_kind(&self, line: &SourceLine, code: &str, from: usize, to: usize) -> value::Kind {
        use value::Kind;
        let typed = |ty: &Ty| match self.strip(ty) {
            Ty::Base {
                encoding: Encoding::Float,
                size: size @ (4 | 8),
                ..
            } => Kind::Float(u64::from(size)),
            Ty::Base {
                encoding: Encoding::Float | Encoding::Other,
                ..
            } => Kind::Unknown,
            Ty::Base { .. }
            | Ty::Pointer { .. }
            | Ty::Named {
                kind: DefKind::Enum,
                ..
            } => Kind::Integer,
            _ => Kind::Unknown,
        };
        if let Some(ty) = self.place(code[from..to].trim()) {
            return typed(&ty);
        }
        // What a declaration of the stored text says, where nothing else is
        // declared in its place.
        let stored = |name: &str| {
            let other = self.retyped.contains_key(name)
                || (self.decls.get(name)).is_some_and(|decl| decl.number.is_some());
            self.spellings.get(name).filter(|_| !other)
        };
        let kind = value::kind(
            code,
            from,
            to,
            &value::Names {
                variable: &|name| match self.place(name) {
                    Some(ty) => typed(&ty),
                    None => stored(name).map_or(Kind::Unknown, |ty| value::spelled(ty)),
                },
                element: &|name| match self.place(name).map(|ty| self.strip(&ty)) {
                    Some(Ty::Pointer { to: of, .. } | Ty::Array { of, .. }) => typed(&of),
                    Some(_) => Kind::Unknown,
                    None => stored(name)
                        .and_then(|ty| ty.strip_suffix("[]").or_else(|| ty.strip_suffix('*')))
                        .map_or(Kind::Unknown, value::spelled),
                },
                field: &|base, name| {
                    self.place(&format!("{base}->{name}"))
                        .map_or(Kind::Unknown, |ty| typed(&ty))
                },
                result: &|name| {
                    line.tokens
                        .iter()
                        .find_map(|token| {
                            let start = token.start as usize;
                            let shown = line.text.get(start..start + usize::from(token.len));
                            self.callee_signature(called(token).filter(|_| shown == Some(name))?)
                        })
                        .map_or(Kind::Unknown, |signature| {
                            match self.float_result(&signature) {
                                Some(size) => Kind::Float(size),
                                None if self.integer_result(&signature).is_some() => Kind::Integer,
                                None => Kind::Unknown,
                            }
                        })
                },
            },
            0,
        );
        // C has these operators for integers alone.
        let bits = operand::operators(code, from, to)
            .iter()
            .map(|operator| operator.precedence())
            .min()
            .is_some_and(|loosest| (operand::OR..=operand::SHIFT).contains(&loosest));
        if bits && kind == Kind::Unknown {
            Kind::Integer
        } else {
            kind
        }
    }

    /// `return v1 | v2 << 0x20;` under a header that returns a structure:
    /// C converts no integer to one, so the structure of the same bits is
    /// written, `return __builtin_bit_cast(struct P, (uint64_t)(v1 | v2 <<
    /// 0x20));`. A number of the structure's size has its bits as it is,
    /// `return __builtin_bit_cast(struct D, a * 5.0f);`: a conversion would
    /// change them. What is neither, and an integer where the structure comes
    /// back in XMM0, stays. A call that returns the structure itself is handed
    /// on. Looks at the line with all other `edits`.
    pub(super) fn struct_return(&self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        let Some(result) = &self.struct_result else {
            return;
        };
        let value = |text: &str| {
            let mut at = returned(text)?;
            if let Some(value) = text[at..].strip_prefix("/*?*/ ") {
                at = text.len() - value.len();
            }
            let end = text.trim_end().strip_suffix(';')?.len();
            // The note of another register, no value, or two registers.
            (at < end && !text[at..].starts_with("/*") && !text[at..].starts_with('{'))
                .then_some((at, end))
        };
        let text = line.text.as_str();
        let Some((at, end)) = value(text) else {
            return;
        };
        let gives_record = line.tokens.iter().any(|token| {
            token.start as usize == at
                && called(token)
                    .and_then(|callee| self.callee_signature(callee))
                    .is_some_and(|signature| {
                        signature
                            .ret
                            .as_ref()
                            .is_some_and(|ret| self.aggregate(ret).is_some())
                    })
        });
        if gives_record
            || edits
                .iter()
                .any(|edit| edit.start < at && at < edit.end || edit.start < end && end < edit.end)
        {
            return;
        }
        let shown = references::shown(line, edits).text;
        let Some((from, to)) = value(&shown) else {
            return;
        };
        let Some(code) = operand::code(&shown) else {
            return;
        };
        let StructResult {
            spelled,
            size,
            in_rax,
        } = result;
        let cast = match self.shown_kind(line, &code, from, to) {
            value::Kind::Integer if *in_rax => format!("(uint{}_t)", size * 8),
            value::Kind::Float(bytes) if bytes == *size => String::new(),
            _ => return,
        };
        let (open, close) = if cast.is_empty() || is_identifier(&shown[from..to]) {
            ("", ")")
        } else {
            ("(", "))")
        };
        let insert = |at: usize, new: String| LineEdit {
            start: at,
            end: at,
            text: new,
            kind: "return",
            was: String::new(),
        };
        // Around whatever else is inserted at either end.
        edits.insert(
            0,
            insert(at, format!("__builtin_bit_cast({spelled}, {cast}{open}")),
        );
        edits.push(insert(end, close.to_owned()));
        edits.sort_by_key(|edit| (edit.start, edit.end));
    }

    /// Leaves out `(uint8_t)` before a variable or member of the type `bool`
    /// or `uint8_t`: C gives either as an `int` of the same value.
    pub(super) fn byte_conversions(&self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        const CAST: &str = "(uint8_t)";
        if line.text.starts_with("//") {
            return;
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
        let text = references::shown(line, edits);
        if !text.text.contains(CAST) {
            return;
        }
        let Some(code) = operand::code(&text.text) else {
            return;
        };
        let mut cut = Vec::new();
        for (at, _) in code.match_indices(CAST) {
            let from = at + CAST.len();
            let to = from + calls::place_length(&code[from..]);
            let after = &code[to..];
            if to == from || after.starts_with(['(', '[', '.', '+']) || after.starts_with("->") {
                continue;
            }
            let place = &code[from..to];
            let byte = self.is_byte(place)
                || self.place(place).is_some_and(|ty| {
                    matches!(
                        self.strip(&ty),
                        Ty::Base {
                            size: 1,
                            encoding: Encoding::Bool | Encoding::Unsigned | Encoding::UnsignedChar,
                            ..
                        }
                    )
                });
            if byte {
                cut.push((at, from));
            }
        }
        for (from, to) in cut.into_iter().rev() {
            text.remove(line, edits, from, to);
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
    }
}
