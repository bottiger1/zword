//! Values of one byte: what a `bool` function returns, and conversions to
//! `uint8_t` of what is one byte already.

use super::*;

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

/// Leaves out what stands above the low byte of the value at `at..semi` of
/// `text`, `(v1 & 0xffffffffffffff00) | ` of `(v1 & 0xffffffffffffff00) | v2`;
/// its length.
pub(super) fn above_low_byte(
    text: &str,
    (at, semi): (usize, usize),
    edits: &mut Vec<LineEdit>,
) -> usize {
    let from = calls::low_byte(&text[at..semi]).from;
    if from > 0 && own::replace(edits, text, at, at + from, String::new(), "return") {
        from
    } else {
        0
    }
}

impl Context<'_> {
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

    /// The type and size of the structure or union `signature` returns in RAX,
    /// as the header names it: System V alone, where the text returns the
    /// register that a class of up to eight bytes with a member that is no
    /// `float` or `double` comes back in.
    pub(super) fn struct_result(&self, signature: &Signature) -> Option<(String, u64)> {
        if self.abi.name != "sysv-x86_64" || self.hidden_return(signature) != Ok(None) {
            return None;
        }
        let ret = signature.ret.as_ref()?;
        self.aggregate(ret)?;
        let size = self.size_of(ret).filter(|size| matches!(size, 4 | 8))?;
        if self.homogeneous(ret, 0).is_some() {
            return None;
        }
        let spelled = c::render(ret, "");
        (!spelled.contains(['(', '[', '*'])).then(|| (spelled.trim().to_owned(), size))
    }

    /// `return v1 | v2 << 0x20;` under a header that returns a structure:
    /// C converts no integer to one, so the structure of the same bits is
    /// written, `return __builtin_bit_cast(struct P, (uint64_t)(v1 | v2 <<
    /// 0x20));`. A call that returns the structure itself is handed on.
    pub(super) fn struct_return(&self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        let Some((spelled, size)) = &self.struct_result else {
            return;
        };
        let text = line.text.as_str();
        let Some(mut at) = returned(text) else {
            return;
        };
        if let Some(value) = text[at..].strip_prefix("/*?*/ ") {
            at = text.len() - value.len();
        }
        let Some(end) = text.trim_end().strip_suffix(';').map(str::len) else {
            return;
        };
        // The note of another register, no value, or two registers.
        if end <= at || text[at..].starts_with("/*") || text[at..].starts_with('{') {
            return;
        }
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
        let bits = size * 8;
        let whole = is_identifier(&text[at..end]);
        let insert = |at: usize, new: String| LineEdit {
            start: at,
            end: at,
            text: new,
            kind: "return",
            was: String::new(),
        };
        let (open, close) = if whole { ("", ")") } else { ("(", "))") };
        edits.push(insert(
            at,
            format!("__builtin_bit_cast({spelled}, (uint{bits}_t){open}"),
        ));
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
