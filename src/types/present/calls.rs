//! Calls under a known prototype: what a parameter's type makes of the
//! argument printed for it, the registers past the parameters, and the
//! results of functions that return nothing.

use super::*;
use crate::decompile::callee_reads::{Destination, FLOAT_READS_SHIFT};
use crate::types::decorated;

/// Starts the note on the registers a call hands on past its prototype's
/// parameters: ` /*~ also rdx, r8 of f */`. The readable view counts them, says
/// so in its `// assumes:` line and takes the notes out
/// (`crate::decompile::guesses`).
pub(crate) const BEYOND: &str = "/*~ also ";

/// A range of a line left out as values past a prototype
/// ([`Context::surplus_values`]), with the edits made inside it before.
pub(super) type Surplus = ((usize, usize), Vec<LineEdit>);

/// The addresses of the direct calls `line` prints.
fn direct_sites(line: &SourceLine) -> Vec<u64> {
    (line.call_sites.iter())
        .filter(|site| !site.indirect)
        .map(|site| site.source.address)
        .collect()
}

/// An argument of a call that its text names as only possible
/// ([`Context::possible_arguments`]).
pub(super) struct PossibleArgument {
    /// Where the list then has its value, if that is an integer.
    pub(super) integer: Option<(usize, usize)>,
    pub(super) edits: Vec<LineEdit>,
}

/// The entries of the note `/* rsi=v1, rcx? */` that ends the arguments of
/// the call whose callee's name ends at `after`, as spans of `text`.
pub(super) fn note_entries(text: &str, after: usize) -> Vec<(usize, usize)> {
    let Some((spans, close)) = argument_list(text, after) else {
        return Vec::new();
    };
    let from = spans.last().map_or(after + 1, |span| span.1);
    let note = &text[from..close];
    let Some(entries) = note
        .trim()
        .strip_prefix("/* ")
        .and_then(|note| note.strip_suffix("? */"))
        .filter(|entries| !entries.contains("/*") && !entries.contains("*/"))
    else {
        return Vec::new();
    };
    let mut at = from + (note.len() - note.trim_start().len()) + "/* ".len();
    entries
        .split(", ")
        .map(|entry| {
            let span = (at, at + entry.len());
            at = span.1 + ", ".len();
            span
        })
        .collect()
}

/// How a call's argument stands for the one byte a parameter reads.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct LowByte {
    /// Where the byte's value starts in the argument: what stands before is
    /// the note of the bits written, or the bits above.
    pub(super) from: usize,
    /// The byte is this number.
    literal: Option<u64>,
}

/// The part of `argument` that gives its low byte: past `/*low 8*/ `, and
/// `low` of `(upper & 0xffffffffffffff00) | low` where `low` is one byte.
pub(super) fn low_byte(argument: &str) -> LowByte {
    let mut from = 0;
    if let Some(rest) = argument.strip_prefix("/*low 8*/ ") {
        from = argument.len() - rest.len();
    }
    let value = &argument[from..];
    if let Some((upper, low)) = guesses::byte_merge(value)
        && pure_argument(upper)
        && (low.starts_with("(uint8_t)") && whole_cast(low)
            || is_identifier(low)
            || super::bytes::truth(low)
            || literal_value(low).is_some_and(|value| value <= 0xff))
    {
        from = argument.len() - low.len();
    }
    LowByte {
        from,
        literal: literal_value(&argument[from..]).map(|value| value & 0xff),
    }
}

/// Whether the cast `text` starts with converts all of it: `(uint8_t)x`,
/// `(uint8_t)(a + b)`, not `(uint8_t)a + b`.
fn whole_cast(text: &str) -> bool {
    let Some((_, value)) = text.split_once(')') else {
        return false;
    };
    is_identifier(value)
        || value.starts_with('(')
            && operand::enclosing(text, text.len() - 1, text.len() - 1)
                == Ok(Some((text.len() - value.len(), text.len() - 1)))
}

/// `Y` of `__float_bits(Y)`, where that call is the whole of `text`: its
/// range.
fn bits_of(text: &str, size: u64) -> Option<(usize, usize)> {
    let open = if size == 4 {
        "__float_bits("
    } else {
        "__double_bits("
    };
    let inner = text.strip_prefix(open)?.strip_suffix(')')?;
    let mut depth = 0usize;
    for byte in inner.bytes() {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    (depth == 0).then_some((open.len(), text.len() - 1))
}

/// The length of the variable or member `text` starts with: `v1`,
/// `s->list[2].mode`.
pub(super) fn place_length(text: &str) -> usize {
    let word = |text: &str| {
        text.bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count()
    };
    let mut at = word(text);
    if at == 0 {
        return 0;
    }
    loop {
        let rest = &text[at..];
        if let Some(member) = rest
            .strip_prefix("->")
            .map(word)
            .filter(|&length| length > 0)
        {
            at += 2 + member;
        } else if let Some(member) = rest.strip_prefix('.').map(word).filter(|&n| n > 0) {
            at += 1 + member;
        } else if rest.starts_with('[')
            && let Ok(Some((_, close))) = operand::enclosing(rest, 1, 1)
        {
            at += close + 1;
        } else {
            return at;
        }
    }
}

/// The registers a Microsoft x64 function leaves as it found them.
const PRESERVED: [&str; 8] = ["rbx", "rbp", "rsi", "rdi", "r12", "r13", "r14", "r15"];

/// Whether an argument is printed as a number an XMM register passes.
pub(super) fn numeric(argument: &str) -> bool {
    let argument = argument.trim_start();
    let argument = argument.strip_prefix("/*?*/ ").unwrap_or(argument);
    ["/*xmm", "/*float*/", "/*double*/", "xmm"]
        .iter()
        .any(|form| argument.starts_with(form))
}

/// Whether every `case` of the text shown is a number from 0 up as an
/// `int`.
pub(super) fn plain_labels(lines: &[SourceLine], edits: &[Vec<LineEdit>]) -> bool {
    lines.iter().zip(edits).all(|(line, edits)| {
        if !line.text.trim_start().starts_with("case ") {
            return true;
        }
        let text = edited_line(line, edits);
        operand::code(&text).is_some_and(|code| {
            code.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .filter(|word| word.starts_with(|c: char| c.is_ascii_digit()))
                .all(|word| literal_value(word).is_some_and(|value| value <= i32::MAX as u64))
        })
    })
}

/// The text the edits make of `lines`, a header without the assumptions one
/// with no `// assumes:` line has after it
/// (`uint64_t f(uint64_t a) { // assumes: ...`).
pub(super) fn shown_texts(lines: &[SourceLine], edits: &[Vec<LineEdit>]) -> Vec<String> {
    lines
        .iter()
        .zip(edits)
        .map(|(line, edits)| {
            let mut text = edited_line(line, edits);
            if line.text.ends_with(") {")
                && let Some(end) = text.find(") { // ")
            {
                text.truncate(end + ") {".len());
            }
            text
        })
        .collect()
}

/// The variables of the text `lines` shows that nothing in it reads, with
/// the lines that only give them a value. `types` is what the layer says of
/// the text.
pub(super) fn unread_lines(
    lines: &[SourceLine],
    edits: &[Vec<LineEdit>],
    types: &Value,
) -> BTreeSet<usize> {
    crate::decompile::unread_text::unread_assignments(
        &shown_texts(lines, edits),
        &guesses::references(types),
    )
}

/// Takes the bits above a byte written into a register,
/// `(v1 & 0xffffffffffffff00) | `, out of the lines of a function without a
/// result whose value only readers of that byte come to: the return was the
/// only one of the whole register.
pub(super) fn unread_upper_bits(lines: &[SourceLine], edits: &mut [Vec<LineEdit>]) {
    const UPPER: &str = " & 0xffffffffffffff00) | ";
    if !lines.iter().any(|line| line.text.contains(UPPER)) {
        return;
    }
    for at in crate::decompile::unread_text::merged_bytes(&shown_texts(lines, edits)) {
        let text = &lines[at].text;
        let Some(start) = text.find(" = (").map(|at| at + " = ".len()) else {
            continue;
        };
        let Some((_, low)) = text[start..]
            .strip_suffix(';')
            .and_then(guesses::byte_merge)
        else {
            continue;
        };
        let end = text.len() - ";".len() - low.len();
        // Another edit in the part that goes, or one that ends in it.
        if edits[at]
            .iter()
            .any(|edit| edit.start < end && edit.end > start)
        {
            continue;
        }
        edits[at].push(LineEdit {
            start,
            end,
            text: String::new(),
            kind: "byte",
            was: String::new(),
        });
        edits[at].sort_by_key(|edit| (edit.start, edit.end));
    }
}

/// The parameters of the stored header of the function at `entry` that no
/// other line of the text `lines` shows names in its code, `unread` aside.
pub(super) fn unnamed_params(
    lines: &[SourceLine],
    edits: &[Vec<LineEdit>],
    unread: &BTreeSet<usize>,
    entry: u64,
) -> BTreeSet<String> {
    let Some(header) = lines.iter().position(|line| own_header(line, entry)) else {
        return BTreeSet::new();
    };
    let mut names: BTreeSet<String> = lines[header]
        .tokens
        .iter()
        .filter(|token| token.kind == TokenKind::Param)
        .filter_map(|token| {
            let at = token.start as usize;
            lines[header].text.get(at..at + usize::from(token.len))
        })
        .map(str::to_owned)
        .collect();
    for (index, (line, edits)) in lines.iter().zip(edits).enumerate() {
        if index == header || line.text.starts_with("//") || unread.contains(&index) {
            continue;
        }
        let text = edited_line(line, edits);
        let code = operand::code(&text).unwrap_or(text);
        for name in names_of(&code) {
            names.remove(name);
        }
    }
    names
}

/// `return f(x);` of a function declared `void`: the call alone, and a
/// `return;` after it but where the function ends.
pub(super) fn void_return(line: &SourceLine, last: bool, edits: &mut Vec<LineEdit>) {
    if line.text.starts_with("//") || !line.text.trim_start().starts_with("return ") {
        return;
    }
    edits.sort_by_key(|edit| (edit.start, edit.end));
    let text = references::shown(line, edits);
    let Some(code) = operand::code(&text.text) else {
        return;
    };
    let from = code.len() - code.trim_start().len();
    let Some(value) = code[from..].strip_prefix("return ") else {
        return;
    };
    let value = value.trim_start();
    let start = code.len() - value.len();
    let Some(open) = value.find('(') else {
        return;
    };
    // A function by name; `__float_bits(x)`, `_mm_add_ps(a, b)` are values.
    let callee = &value[..open];
    let called = !callee.starts_with('_')
        && callee.starts_with(|c: char| c.is_ascii_alphabetic())
        && callee
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'~'));
    let closed = matches!(
        operand::enclosing(value, open + 1, open + 1),
        Ok(Some((_, close))) if value[close + 1..].trim() == ";"
    );
    if !called || !closed {
        return;
    }
    text.remove(line, edits, from, start);
    if !last {
        let end = line.text.trim_end().len();
        edits.push(LineEdit {
            start: end,
            end,
            text: " return;".to_owned(),
            kind: "return",
            was: String::new(),
        });
    }
    edits.sort_by_key(|edit| (edit.start, edit.end));
}

/// Where `code` names the stack pointer, `rsp - 0x28` as a whole, and the
/// offset from it.
pub(super) fn stack_addresses(code: &str, stack_pointer: &str) -> Vec<(usize, usize, i64)> {
    let word = |b: Option<u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_');
    code.match_indices(stack_pointer)
        .filter_map(|(from, name)| {
            let end = from + name.len();
            if word(code[..from].bytes().next_back()) || word(code[end..].bytes().next()) {
                return None;
            }
            let rest = &code[end..];
            let (sign, digits) = match rest.strip_prefix(" - ") {
                Some(digits) => (-1, digits),
                None => (1, rest.strip_prefix(" + ").unwrap_or("")),
            };
            let length = digits.bytes().take_while(|&b| word(Some(b))).count();
            let value = literal_value(&digits[..length])
                .filter(|_| {
                    // `rsp - 0x28 * v1` is no such offset.
                    !digits[length..].starts_with(" *") && !digits[length..].starts_with(" <<")
                })
                .and_then(|value| i64::try_from(value).ok());
            Some(match value {
                Some(value) => (from, end + 3 + length, sign * value),
                None => (from, end, 0),
            })
        })
        .collect()
}

/// Whether the stored text of an argument names the XMM register it is in,
/// after other notes too: `/*?*/ /*xmm2*/ v1`.
pub(super) fn in_number_register(argument: &str) -> bool {
    let mut rest = argument;
    while let Some(note) = rest.strip_prefix("/*") {
        if ["xmm", "float*/", "double*/"]
            .iter()
            .any(|form| note.starts_with(form))
        {
            return true;
        }
        let Some((_, after)) = note.split_once("*/") else {
            return false;
        };
        rest = after.trim_start();
    }
    rest.starts_with("xmm")
}

/// What a stack slot noted `float` holds by the callee's prototype
/// ([`Context::stack_integers`]).
pub(super) enum SlotBits {
    /// A parameter that is no `float`, with its type where that is known.
    Known(Option<Ty>),
    /// Which parameter it is cannot be told.
    Open,
}

/// An address in the frame: `rsp - 8 + v1 * 4 - 0x30`.
struct Sum {
    from: usize,
    to: usize,
    /// The numbers of it together.
    offset: i64,
    /// It has a term that is no number.
    indexed: bool,
}

/// The sum the stack pointer at `at` of `code` is a term of.
fn stack_sum(code: &str, at: usize, stack_pointer: &str) -> Sum {
    let (mut from, mut to) = match operand::enclosing(code, at, at) {
        Ok(Some((open, close))) => (open + 1, close),
        _ => (0, code.trim_end().trim_end_matches(';').len()),
    };
    let operators = operand::operators(code, from, to);
    for operator in &operators {
        if operator.precedence() < operand::ADD {
            if operator.at < at {
                from = operator.end();
            } else {
                to = to.min(operator.at);
            }
        }
    }
    from += code[from..to].len() - code[from..to].trim_start().len();
    to = from + code[from..to].trim_end().len();
    let (mut offset, mut indexed) = (0i64, false);
    let mut term = (from, 1i64);
    let steps = operators
        .iter()
        .filter(|step| step.precedence() == operand::ADD && step.at > from && step.at < to)
        .map(|step| (step.at, step.end(), if step.text == "-" { -1 } else { 1 }))
        .chain([(to, to, 1)]);
    for (end, next, sign) in steps {
        let text = code[term.0..end].trim();
        match literal_value(text) {
            Some(value) => {
                offset = offset.wrapping_add((value as i64).wrapping_mul(term.1));
            }
            None => indexed |= text != stack_pointer,
        }
        term = (next, sign);
    }
    Sum {
        from,
        to,
        offset,
        indexed,
    }
}

impl Context<'_> {
    /// Finds the frame slots with a name whose bytes the text also reaches
    /// otherwise: by the address, which a call or an index takes, or by an
    /// access of another size. `count = 1; f(rsp - 0x20);` does not say that
    /// `f` sees `count`. A name that holds while nothing takes the address
    /// (`value_slots`) goes for an atomic operation on its bytes too, of which
    /// the source has the address.
    pub(super) fn plan_slots(&mut self, function: &[SourceLine]) {
        self.aliased_slots.clear();
        // The caller's stack arguments: the header lists them (`stack_8`), and
        // one it does not list stays the memory it is. A local of its name
        // would have no value.
        let received = match self.abi.name {
            "win64" => 0x28,
            "sysv-x86_64" => 8,
            _ => i64::MAX,
        };
        self.slots.retain(|&offset, _| offset < received);
        if self.slots.is_empty() {
            return;
        }
        // An object is not one value: the text may reach into it from another
        // stack address (`rsp - 0x58 + v3 + 0x20`).
        self.aliased_slots = self
            .slots
            .iter()
            .filter(|(_, var)| {
                let ty = self.strip(&var.ty);
                matches!(ty, Ty::Array { .. }) || self.aggregate(&ty).is_some()
            })
            .map(|(&offset, _)| offset)
            .collect();
        let sized: Vec<(i64, i64, bool)> = self
            .slots
            .iter()
            .filter_map(|(&offset, var)| {
                let size = i64::try_from(self.size_of(&var.ty)?).ok()?;
                Some((offset, size, self.floating(&var.ty)))
            })
            .collect();
        let mut atomic = HashSet::new();
        for line in function {
            let named = line.text.contains("&local_");
            if line.text.starts_with("//") || !named && !line.text.contains(self.stack_pointer) {
                continue;
            }
            let Some(code) = operand::code(&line.text) else {
                continue;
            };
            for (at, _) in code.match_indices("&local_") {
                let name = &code[at + 1..];
                let end = name.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
                atomic.extend(slot_offset(&name[..end.unwrap_or(name.len())]));
            }
            for (at, end_at, _) in stack_addresses(&code, self.stack_pointer) {
                let Sum {
                    from,
                    to,
                    offset,
                    indexed,
                } = stack_sum(&code, at, self.stack_pointer);
                let read = code[..from]
                    .strip_suffix("*)(")
                    .filter(|_| code[to..].starts_with(')'))
                    .and_then(|before| before.rsplit_once("*("));
                if read.is_some_and(|(before, _)| before.ends_with('&')) {
                    atomic.insert(offset);
                }
                let access = read.and_then(|(_, ty)| match ty {
                    "float" => Some((4, true)),
                    "double" => Some((8, true)),
                    _ => {
                        let bits = ty.trim_start_matches('u').strip_prefix("int")?;
                        let bits: i64 = bits.strip_suffix("_t")?.parse().ok()?;
                        Some((bits / 8, false))
                    }
                });
                // The operand of an operation shown by name keeps its address:
                // `src=*(uint32_t*)(rsp - 8 - 8)`.
                let named = (from, to) == (at, end_at)
                    && read.is_some_and(|(before, _)| !before.ends_with('='));
                let bytes = access.map_or(1, |(size, _)| size);
                let end = offset.saturating_add(bytes);
                let mut found = false;
                for &(start, size, float) in &sized {
                    if offset < start.saturating_add(size) && start < end {
                        // A scalar has no elements an index chooses from.
                        found |= !indexed || size > bytes;
                        if indexed || !named || offset != start || access != Some((size, float)) {
                            self.aliased_slots.insert(start);
                        }
                    }
                }
                if !indexed && access.is_some() {
                    continue;
                }
                // What a value holds may be stepped from there to any object
                // (`v1 = rsp - 0x48; *(v1 + v2 * 4 + 0x10)`, where nothing
                // is at 0x48), and so may an index that starts elsewhere.
                let kept = access.is_none()
                    && code[..from].rsplit_once(" = ").is_some_and(|(_, before)| {
                        let mut last = ' ';
                        // `v1 = f(rsp - 0x20)` keeps none.
                        !before.chars().any(|next| {
                            let word = last.is_ascii_alphanumeric() || last == '_';
                            last = next;
                            next == '(' && word
                        })
                    });
                if (indexed && kept) || (!found && (indexed || kept)) {
                    self.aliased_slots
                        .extend(sized.iter().map(|&(start, ..)| start));
                } else if indexed
                    && let Some(&(start, ..)) = sized
                        .iter()
                        .find(|&&(start, size, _)| start >= end && size > bytes)
                {
                    // `a[i - 1]`: the address is that of the object below.
                    self.aliased_slots.insert(start);
                }
            }
        }
        let (values, aliased) = (&self.value_slots, &self.aliased_slots);
        self.slots.retain(|offset, _| {
            !values.contains(offset) || !aliased.contains(offset) && !atomic.contains(offset)
        });
    }

    /// Gives parameters and frame slots names of their own where the text
    /// would name two things alike: a source variable of an inner scope
    /// hides the outer one of its name, and two loops each have their `i`,
    /// while the text declares every local at the function's start; and a
    /// source name may be one the printer gives a value (`v1`), or that of a
    /// function or global the text names. The parameters keep their names
    /// first, then the slots in the order the text first names them; the
    /// others are shown with a number (`i_2`).
    pub(super) fn plan_names(&mut self, function: &[SourceLine]) {
        self.parameter_names.clear();
        self.slot_names.clear();
        let mut parameters: Vec<(String, String)> = self
            .typed_params
            .iter()
            .map(|&register| (register.to_owned(), self.stated_name(register)))
            .filter(|(register, name)| register != name)
            .collect();
        parameters.sort();
        if self.slots.is_empty() && parameters.is_empty() {
            return;
        }
        let mut taken: HashSet<String> = HashSet::new();
        // The slots the text names, in its order.
        let mut present: Vec<i64> = Vec::new();
        let mut known: HashSet<i64> = HashSet::new();
        for line in function {
            if line.text.starts_with("//") {
                continue;
            }
            // The function's own name is outside of its variables' scope.
            let header = own_header(line, self.entry);
            for token in &line.tokens {
                let at = token.start as usize;
                let Some(name) = line.text.get(at..at + usize::from(token.len)) else {
                    continue;
                };
                let name = name.trim_start_matches('&');
                match token.kind {
                    TokenKind::Function if header => {}
                    TokenKind::Local
                    | TokenKind::Param
                    | TokenKind::Function
                    | TokenKind::Import => {
                        if let Some(offset) = slot_offset(name)
                            && known.insert(offset)
                        {
                            present.push(offset);
                        }
                        if !taken.contains(name) {
                            taken.insert(name.to_owned());
                        }
                    }
                    TokenKind::Global => {
                        let address = name
                            .strip_prefix("g_")
                            .and_then(|hex| u64::from_str_radix(hex, 16).ok());
                        if let Some(address) = address
                            && let Some((&start, global)) =
                                self.globals.range(..=address).next_back()
                            && address - start < global.size
                            && let Some(shown) =
                                self.set.global_name(start).or(global.name.as_deref())
                        {
                            taken.insert(shown.to_owned());
                        }
                        taken.insert(name.to_owned());
                    }
                    _ => {}
                }
            }
            if !self.slots.is_empty()
                && line.text.contains(self.stack_pointer)
                && let Some(code) = operand::code(&line.text)
            {
                present.extend(
                    stack_addresses(&code, self.stack_pointer)
                        .into_iter()
                        .map(|(_, _, offset)| offset)
                        .filter(|offset| {
                            !self.aliased_slots.contains(offset) && known.insert(*offset)
                        }),
                );
            }
        }
        let slots: Vec<(i64, String)> = present
            .iter()
            .filter_map(|&offset| {
                let var = self.slots.get(&offset)?;
                (!self.names_a_parameter(var))
                    .then(|| Some((offset, var.name.clone()?)))
                    .flatten()
            })
            .collect();
        // No number makes a name another variable has.
        let stated: HashSet<String> = parameters
            .iter()
            .map(|(_, name)| name.clone())
            .chain(slots.iter().map(|(_, name)| name.clone()))
            .collect();
        let mut give = |name: &str| -> Option<String> {
            if taken.insert(name.to_owned()) {
                return None;
            }
            let free = (2u32..)
                .map(|number| format!("{name}_{number}"))
                .find(|other| {
                    !taken.contains(other)
                        && !stated.contains(other)
                        && !globals::has_numbered(self.set, other)
                })?;
            taken.insert(free.clone());
            Some(free)
        };
        for (register, name) in &parameters {
            if let Some(name) = give(name) {
                self.parameter_names.insert(register.clone(), name);
            }
        }
        for (offset, name) in &slots {
            if let Some(name) = give(name) {
                self.slot_names.insert(*offset, name);
            }
        }
    }

    /// The `float` or `double` size of a parameter.
    pub(super) fn scalar(&self, ty: &Ty) -> Option<u64> {
        match self.strip(ty) {
            Ty::Base {
                encoding: Encoding::Float,
                size: size @ (4 | 8),
                ..
            } => Some(u64::from(size)),
            _ => None,
        }
    }

    /// The edits that show the argument at `from..to` of `text` for a `bool`
    /// parameter as the byte the callee reads: `true` for `1`, what is
    /// written of the byte alone (`(v4 & ~0xff) | 1`), a value of one byte as
    /// it is, any other through `(uint8_t)`. `cut` takes the changes that
    /// leave a part of the argument out. `cast`, for a virtual call, converts to
    /// the parameter's type where that is an enum of `bool`, for which a number
    /// has its own name.
    pub(super) fn bool_argument(
        &self,
        text: &str,
        (from, to): (usize, usize),
        cast: Option<&str>,
        out: &mut Vec<LineEdit>,
        cut: &mut Vec<LineEdit>,
    ) {
        let argument = &text[from..to];
        let low = low_byte(argument);
        let edit = |start: usize, end: usize, new: &str| LineEdit {
            start,
            end,
            text: new.to_owned(),
            kind: "argument",
            was: text[start..end].to_owned(),
        };
        if let Some(value @ (0 | 1)) = low.literal {
            // An enumerator, where the parameter is an enum.
            let shown = match (cast.unwrap_or(""), value) {
                ("", 1) => "true".to_owned(),
                ("", _) => "false".to_owned(),
                _ if literal_value(argument) == Some(value) => return,
                (cast, _) => format!("{cast}{value}"),
            };
            cut.push(edit(from, to, &shown));
            return;
        }
        let start = from + low.from;
        let value = &text[start..to];
        if low.from > 0 {
            cut.push(edit(from, start, ""));
        }
        let byte = value.starts_with("(uint8_t)") && whole_cast(value)
            || is_identifier(value) && self.integer_widths.get(value) == Some(&1)
            || self.is_byte(value)
            || cast.is_some() && super::bytes::truth(&format!("({value})"));
        if byte {
            return;
        }
        let cast = cast.unwrap_or("");
        if is_identifier(value) {
            out.push(edit(start, start, &format!("{cast}(uint8_t)")));
        } else {
            out.push(edit(start, start, &format!("{cast}(uint8_t)(")));
            out.push(edit(to, to, ")"));
        }
    }

    /// The edits that show the argument at `from..to` of `text`, which a
    /// stack slot passes, as the `float` or `double` of `size` bytes its
    /// parameter is: the text has the slot's bits, which C would convert as
    /// the integer they are.
    pub(super) fn stack_number(
        &self,
        text: &str,
        (mut from, to): (usize, usize),
        size: u64,
        out: &mut Vec<LineEdit>,
    ) {
        let edit = |start: usize, end: usize, new: String| LineEdit {
            start,
            end,
            text: new,
            kind: "argument",
            was: text[start..end].to_owned(),
        };
        let mut narrow = false;
        // The doubt whether it is one of the arguments stays.
        if text[from..to].starts_with("/*?*/ ") {
            from += "/*?*/ ".len();
        }
        if let Some(rest) = text[from..to].strip_prefix("/*low ") {
            let Some((bits, rest)) = rest.split_once("*/ ") else {
                return;
            };
            if bits != "32" || size != 4 {
                return;
            }
            narrow = true;
            let start = to - rest.len();
            out.push(edit(from, start, String::new()));
            from = start;
        } else if text[from..to].starts_with("/*") {
            return;
        }
        let value = &text[from..to];
        if let Some(bits) = literal_value(value)
            && let Some(number) = own::float_literal(bits, size)
        {
            out.push(edit(from, to, number));
        } else if let Some((start, end)) = bits_of(value, size) {
            out.push(edit(from, from + start, String::new()));
            out.push(edit(from + end, to, String::new()));
        } else {
            let word = size == 8
                || narrow
                || is_identifier(value) && self.integer_widths.get(value) == Some(&4);
            let scalar = if size == 4 { "float" } else { "double" };
            let (open, close) = if word {
                (format!("__{scalar}_from_bits("), ")")
            } else {
                (format!("__{scalar}_from_bits((uint32_t)("), "))")
            };
            out.push(edit(from, from, open));
            out.push(edit(to, to, close.to_owned()));
        }
    }

    /// Drops the notes `/*float*/ ` and `/*double*/ ` of the arguments of
    /// `line` whose place in the call says it: the callee's prototype has a
    /// parameter of the very type there, and what is printed is a number of
    /// it. Under System V, whose text lists the floating-point arguments
    /// last, only where the prototype does too.
    pub(super) fn placed_floats(&self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        let text = line.text.as_str();
        if !text.contains("/*float*/ ") && !text.contains("/*double*/ ") {
            return;
        }
        let Some(code) = operand::code(text) else {
            return;
        };
        for token in &line.tokens {
            let Some(address) = called(token) else {
                continue;
            };
            let after = token.start as usize + usize::from(token.len);
            let Some(signature) = self.callee_signature(address) else {
                continue;
            };
            let Some(spans) = call_arguments(text, after) else {
                continue;
            };
            if signature.variadic
                || spans.len() != signature.params.len()
                || self.hidden_return(&signature) != Ok(None)
                || self.folded(address)
            {
                continue;
            }
            let sizes: Vec<Option<u64>> = signature
                .params
                .iter()
                .map(|(_, ty)| self.scalar(ty))
                .collect();
            let integers = self.stack_integers(line);
            let noted = |&(from, to): &(usize, usize)| match text[from..to].trim_start() {
                argument if integers.contains_key(&(to - argument.len())) => None,
                argument if argument.starts_with("/*float*/ ") => Some(4),
                argument if argument.starts_with("/*double*/ ") => Some(8),
                _ => None,
            };
            // Every argument of its parameter's class, or the text places
            // them otherwise than the prototype.
            let registers = if self.abi.name == "win64" {
                4
            } else {
                usize::MAX
            };
            let agrees = spans
                .iter()
                .zip(&sizes)
                .enumerate()
                .all(|(index, (span, size))| {
                    noted(span) == *size || index >= registers && noted(span).is_none()
                });
            let last = self.abi.name == "win64"
                || sizes
                    .iter()
                    .skip_while(|size| size.is_none())
                    .all(Option::is_some);
            if !agrees || !last {
                continue;
            }
            for (&(from, to), size) in spans.iter().zip(&sizes) {
                let (Some(size), Some(_)) = (size, noted(&(from, to))) else {
                    continue;
                };
                let start = from + text[from..to].len() - text[from..to].trim_start().len();
                let note = if *size == 4 {
                    "/*float*/ "
                } else {
                    "/*double*/ "
                };
                let at = start + note.len();
                let end = from + text[from..to].trim_end().len();
                if self.shown_number(line, &code, (at, end), *size, edits) {
                    own::replace(edits, text, start, at, String::new(), "argument");
                }
            }
        }
    }

    /// The notes `/*float*/ ` of `line` on arguments a direct Microsoft x64
    /// call passes in a stack slot whose parameter the callee's prototype
    /// declares as something else, each with what it is then. The stored
    /// text says `float` where the callee's code computes with the slot as
    /// one, which it also does with the bits it takes from an integer; what
    /// is stated of the parameter decides.
    pub(super) fn stack_integers(&self, line: &SourceLine) -> BTreeMap<usize, SlotBits> {
        const NOTE: &str = "/*float*/ ";
        let text = line.text.as_str();
        let mut found = BTreeMap::new();
        if self.abi.name != "win64" || !text.contains(NOTE) {
            return found;
        }
        for token in &line.tokens {
            let Some(signature) = called(token).and_then(|address| self.callee_signature(address))
            else {
                continue;
            };
            let after = token.start as usize + usize::from(token.len);
            let Some((spans, _)) = argument_list(text, after) else {
                continue;
            };
            let folded = called(token).is_some_and(|address| self.folded(address));
            let hidden = self.hidden_return(&signature);
            for (position, &(from, to)) in spans.iter().enumerate().skip(4) {
                let argument = text[from..to].trim_start();
                if !argument.starts_with(NOTE) {
                    continue;
                }
                let declared = |index: usize| signature.params.get(index).map(|(_, ty)| ty);
                let number = |ty: &Ty| self.scalar(ty) == Some(4);
                // Of functions the linker made one, the type is one's.
                let bits = |ty: &Ty| SlotBits::Known((!folded).then(|| ty.clone()));
                let slot = match hidden {
                    // The result's pointer takes a place before it.
                    Ok(place) => {
                        let before = place.is_some_and(|place| place < position);
                        declared(position - usize::from(before))
                            .filter(|ty| !number(ty))
                            .map(bits)
                    }
                    // Whether there is one is not known.
                    Err(()) => match (declared(position), declared(position - 1)) {
                        (Some(ty), Some(before)) if !number(ty) && !number(before) => {
                            Some(SlotBits::Known(None))
                        }
                        (Some(ty), Some(before)) if number(ty) && number(before) => None,
                        (None, Some(before)) if number(before) => None,
                        (None, None) => None,
                        _ => Some(SlotBits::Open),
                    },
                };
                if let Some(slot) = slot {
                    found.insert(to - argument.len(), slot);
                }
            }
        }
        found
    }

    /// Shows `/*xmm1*/ ?` for an argument of a direct Microsoft x64 call the
    /// text reads from the integer register of a position whose parameter is
    /// a `float` or `double`. The convention passes that one in the XMM
    /// register of the position, and what the integer register holds is left
    /// over: the stored text, which has no prototype, lists it where the
    /// callee does not read the parameter. What the XMM register holds is
    /// not known here. An argument that calls or loads stays, marked, and so
    /// does each under a prototype no debug information gives: that one is
    /// not checked against the code.
    pub(super) fn left_over_integers(&self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        let text = line.text.as_str();
        let start = text.trim_start();
        if self.abi.name != "win64"
            || start.starts_with("//")
            || start.starts_with("extern ")
            || own_header(line, self.entry)
        {
            return;
        }
        let mut code = None;
        for token in &line.tokens {
            let Some(address) = called(token) else {
                continue;
            };
            let after = token.start as usize + usize::from(token.len);
            let Some(signature) = self.callee_signature(address) else {
                continue;
            };
            // A callee with `...` takes a number in both registers.
            if signature.variadic || self.folded(address) {
                continue;
            }
            let Some(spans) = call_arguments(text, after) else {
                continue;
            };
            let debug_info = self
                .set
                .get(store::SIGNATURE, &annotations::address_key(address))
                .is_some_and(|entry| store::unpack(&entry.value)["source"] == store::DEBUG_INFO);
            for (register, index) in self.parameter_registers(&signature) {
                let Some(&(from, to)) = register
                    .strip_prefix("xmm")
                    .and_then(|position| position.parse::<usize>().ok())
                    .and_then(|position| spans.get(position))
                else {
                    continue;
                };
                if self.scalar(&signature.params[index].1).is_none() {
                    continue;
                }
                let argument = text[from..to].trim();
                if matches!(argument, "" | "?") || in_number_register(argument) {
                    continue;
                }
                let start = to - text[from..to].trim_start().len();
                let end = start + argument.len();
                if code.is_none() {
                    code = operand::code(text);
                }
                let Some(code) = &code else {
                    return;
                };
                if matches!(
                    self.printed_kind(line, code, start, end),
                    Kind::Float(_) | Kind::Vector
                ) {
                    continue;
                }
                let within = |edit: &LineEdit| start <= edit.start && edit.end <= end;
                let part = |edit: &LineEdit| !within(edit) && edit.start < end && start < edit.end;
                if debug_info && pure_argument(argument) && !edits.iter().any(part) {
                    // An insertion at either end is of this argument too.
                    edits.retain(|edit| !within(edit));
                    own::replace(
                        edits,
                        text,
                        start,
                        end,
                        format!("/*{register}*/ ?"),
                        "argument",
                    );
                } else if !argument.starts_with("/*?*/") {
                    surround(
                        edits,
                        vec![LineEdit {
                            start,
                            end: start,
                            text: "/*?*/ ".to_owned(),
                            kind: "argument",
                            was: String::new(),
                        }],
                    );
                }
            }
        }
    }

    /// Whether `at..end` of `line` is a number of `size` bytes as `edits`
    /// show it.
    fn shown_number(
        &self,
        line: &SourceLine,
        code: &str,
        (at, end): (usize, usize),
        size: u64,
        edits: &[LineEdit],
    ) -> bool {
        let end = at + code[at..end].trim_end().len();
        let within: Vec<&LineEdit> = edits
            .iter()
            .filter(|edit| at <= edit.start && edit.end <= end)
            .collect();
        // One edit straddles the argument.
        if edits
            .iter()
            .any(|edit| edit.start < at && at < edit.end || edit.start < end && end < edit.end)
        {
            return false;
        }
        if let [edit] = within[..]
            && (edit.start, edit.end) == (at, end)
        {
            let member = edit.kind == "argument"
                && self.float_member(code, &edit.was, at, size).as_ref() == Some(&edit.text);
            let parameter = edit.kind == "parameter"
                && self
                    .vars
                    .get(&edit.was)
                    .is_some_and(|var| self.scalar(&var.ty) == Some(size));
            // A read of the number as a member of the type.
            let field =
                edit.kind == "field" && self.printed_kind(line, code, at, end) == Kind::Float(size);
            return member || parameter || field;
        }
        let opens = if size == 4 {
            ["__float_from_bits(", "_mm_cvtss_f32((__m128)(", "*(float*)"]
        } else {
            [
                "__double_from_bits(",
                "_mm_cvtsd_f64((__m128d)(",
                "*(double*)",
            ]
        };
        if within
            .iter()
            .any(|edit| edit.start == at && opens.contains(&edit.text.as_str()))
        {
            return true;
        }
        // The bits taken of a number, and only that taken away.
        let value = &code[at..end];
        if let Some((from, to)) = bits_of(value, size)
            && within.len() == 2
            && within[0].text.is_empty()
            && within[1].text.is_empty()
            && (within[0].start, within[0].end) == (at, at + from)
            && (within[1].start, within[1].end) == (at + to, end)
        {
            return self.printed_kind(line, code, at + from, at + to) == Kind::Float(size);
        }
        // A member stands for the number or integer the text reads there, a
        // converted pointer or integer parameter for what its register held.
        let same = |edit: &&LineEdit| {
            edit.kind == "field"
                || edit.kind == "parameter"
                    && self
                        .vars
                        .get(&edit.was)
                        .is_some_and(|var| self.scalar(&var.ty).is_none())
        };
        within.iter().all(same) && self.printed_kind(line, code, at, end) == Kind::Float(size)
    }

    /// Whether the PDB's name for the function at `callee` is one of the C
    /// runtime's, whose documented declaration has as many parameters as
    /// `signature`: the other names a linker map has there are the runtime's
    /// own for it (`stricmp`, `strcmpi`).
    fn runtime_routine(&self, callee: u64, signature: &Signature) -> bool {
        use crate::decompile::protos;
        self.set
            .get(store::SIGNATURE, &annotations::address_key(callee))
            .and_then(|entry| entry.value["name"].as_str())
            .and_then(|name| protos::lookup_exact(protos::Family::Windows, name))
            .is_some_and(|known| {
                !known.is_variadic()
                    && !known.is_unprototyped()
                    && known.param_count() == signature.params.len()
            })
    }

    /// The declaration the C standard gives the runtime's routine at
    /// `callee` that is written in assembly, of which its PDB says no more
    /// than `void memcpy(void)`: the arguments are what the declaration
    /// says, whatever other name of the same kind the routine has too
    /// (`memmove`).
    pub(super) fn assembly_prototype(&self, callee: u64) -> Option<Signature> {
        let entry = self
            .set
            .get(store::SIGNATURE, &annotations::address_key(callee))
            .filter(|_| self.abi.name == "win64")?;
        let value = store::unpack(&entry.value);
        // A function of the program may be named `exp` too, and take nothing.
        // Its C++ name is another, or its module is no assembler's.
        let decorated = |name: &str| name.starts_with('?');
        if value["source"] != store::DEBUG_INFO
            || value["assembly"] != true
            || value["linkage_name"].as_str().is_some_and(decorated)
        {
            return None;
        }
        let stated = store::in_text::signature_from_json(self.set, &value).ok()?;
        if stated.ret.is_some() || !stated.params.is_empty() {
            return None;
        }
        let name = entry.value["name"].as_str()?;
        // One number, which the runtime's math routines take in XMM0.
        let number = match name.strip_prefix("__libm_sse2_").unwrap_or(name) {
            "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "exp" | "log" | "log10" | "sin_"
            | "cos_" | "sincos_" => Some(8),
            "sinf" | "cosf" | "tanf" | "asinf" | "acosf" | "atanf" | "expf" | "logf" | "log10f"
            | "sincosf_" => Some(4),
            _ => None,
        };
        let (pointers, size) = match name {
            "strlen" => (1, false),
            "strcmp" | "strcpy" | "strcat" => (2, false),
            "memcpy" | "memmove" | "memcmp" | "strncmp" | "strncpy" | "strncat" => (2, true),
            "memset" | "memchr" => (1, true),
            _ if number.is_some() => (0, false),
            _ => return None,
        };
        let pointer = || {
            let ty = Ty::Pointer {
                to: Box::new(Ty::Void),
                size: self.abi.pointer_size,
                reference: false,
            };
            (String::new(), ty)
        };
        let integer = |name: &str, encoding, size| {
            let ty = Ty::Base {
                name: name.to_owned(),
                encoding,
                size,
            };
            (String::new(), ty)
        };
        let mut params = vec![pointer(); pointers];
        if let Some(number) = number {
            let (name, bytes) = if number == 4 {
                ("float", 4)
            } else {
                ("double", 8)
            };
            params = vec![integer(name, Encoding::Float, bytes)];
        }
        if matches!(name, "memset" | "memchr") {
            params.push(integer("int", Encoding::Signed, 4));
        }
        if size {
            params.push(integer("unsigned __int64", Encoding::Unsigned, 8));
        }
        Some(Signature { params, ..stated })
    }

    /// The prototype the decorated name of the function at `callee` states,
    /// where a PDB has no record of the function but its one public symbol.
    pub(super) fn public_prototype(&self, callee: u64) -> Option<Signature> {
        let entry = self
            .set
            .get(store::PUBLIC, &annotations::address_key(callee))
            .filter(|_| self.abi.name == "win64")?;
        let value = store::unpack(&entry.value);
        store::in_text::signature_from_json(self.set, value.get("signature")?).ok()
    }

    /// Names the constants a call of the constructor `callee` passes for
    /// enumerations, its arguments opening at `after` of `text`: by the
    /// decorated name, where a PDB has nothing else of it. Only where the call
    /// shows one integer for each parameter of the name, and so no flag the
    /// name leaves out moves them.
    pub(super) fn constructor_enumerators(
        &self,
        text: &str,
        after: usize,
        callee: u64,
        out: &mut Vec<LineEdit>,
    ) {
        let Some(signature) = self.public_constructor(callee) else {
            return;
        };
        let Some(spans) = call_arguments(text, after) else {
            return;
        };
        if signature.variadic
            || spans.len() != signature.params.len()
            || (signature.params.iter())
                .any(|(_, ty)| !integer_class(ty, &self.abi, &self.resolvers, 0))
        {
            return;
        }
        for ((from, to), (_, ty)) in spans.into_iter().zip(&signature.params) {
            let argument = &text[from..to];
            let start = from + argument.len() - argument.trim_start().len();
            let argument = argument.trim();
            let values = self.enum_of_type(ty).filter(|values| values.size == 4);
            let Some((values, value)) = values.zip(literal_value(argument)) else {
                continue;
            };
            let Some(name) = self.enumerator(&values, value, values.size, text) else {
                continue;
            };
            self.note_unseen_fold(callee);
            out.push(LineEdit {
                start,
                end: start + argument.len(),
                text: name,
                kind: "enumerator",
                was: argument.to_owned(),
            });
        }
    }

    /// The parameters of the constructor at `callee` that takes an
    /// enumeration, where a PDB has no record of it but its one public symbol.
    fn public_constructor(&self, callee: u64) -> Option<Signature> {
        let entry = self
            .set
            .get(store::PUBLIC, &annotations::address_key(callee))
            .filter(|_| self.abi.name == "win64")?;
        let value = store::unpack(&entry.value);
        if value["names"].as_u64() != Some(1) || !store::from_pdb(self.set, &value) {
            return None;
        }
        // `W4`: an enumeration.
        let name = value["linkage_name"].as_str()?;
        (name.starts_with("??0") && name.contains("W4"))
            .then(|| decorated::constructor(name))
            .flatten()
    }

    /// Whether identical code folding merged the function at `callee` with
    /// one that passes its values otherwise.
    pub(super) fn folded(&self, callee: u64) -> bool {
        self.set
            .get(store::SIGNATURE, &annotations::address_key(callee))
            .is_some_and(|entry| store::unpack(&entry.value)["folded_passing_differs"] == true)
    }

    /// Shows what a function that returns `bool` leaves in AL as `true` or
    /// `false` where the value at `at..semi` of `text` gives that byte as a
    /// number: `return (v1 & 0xffffffffffffff00) | 0;` is `return false;`.
    pub(super) fn bool_byte(
        &self,
        text: &str,
        (at, semi): (usize, usize),
        edits: &mut Vec<LineEdit>,
    ) -> bool {
        let value = &text[at..semi];
        let value = value
            .strip_prefix("(uint8_t)")
            .filter(|_| whole_cast(value))
            .map_or(value, |inner| {
                inner
                    .strip_prefix('(')
                    .and_then(|inner| inner.strip_suffix(')'))
                    .unwrap_or(inner)
            });
        let Some(byte @ (0 | 1)) = low_byte(value).literal else {
            return false;
        };
        let new = if byte == 1 { "true" } else { "false" };
        own::replace(edits, text, at, semi, new.to_owned(), "return")
    }

    /// Leaves out the integer conversion of a value of an enum where C has
    /// the enum itself: `switch ((uint32_t)mode)`, `(uint32_t)s->mode ==
    /// ON`, an argument of a parameter and the value of a variable of that
    /// enum. `labels`: no `case` of the text is negative as an `int`.
    pub(super) fn enum_conversions(
        &self,
        line: &SourceLine,
        labels: bool,
        edits: &mut Vec<LineEdit>,
    ) {
        if line.text.starts_with("//") {
            return;
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
        let text = references::shown(line, edits);
        if !text.text.contains("(uint32_t)") {
            return;
        }
        let Some(code) = operand::code(&text.text) else {
            return;
        };
        const CAST: &str = "(uint32_t)";
        let mut cut = Vec::new();
        for (at, _) in code.match_indices(CAST) {
            let from = at + CAST.len();
            let to = from + place_length(&code[from..]);
            if to == from || code[to..].starts_with('(') {
                continue;
            }
            let Some(values) = self
                .place(&code[from..to])
                .and_then(|ty| self.enum_of_type(&ty))
                .filter(|values| values.size == 4)
            else {
                continue;
            };
            let (before, after) = (&code[..at], &code[to..]);
            let same = |ty: &Ty| self.canonical(ty, 0) == self.canonical(&values.ty, 0);
            let alone = before.ends_with(['(', ' '])
                && !before
                    .trim_end()
                    .ends_with(['+', '-', '*', '/', '%', '<', '>', '=', '!', '~', '^'])
                || ["= ", "&& ", "|| "].iter().any(|end| {
                    before.ends_with(end) && !before.ends_with("== ") && !before.ends_with("!= ")
                });
            let compared = ["== ", "!= "].iter().any(|operator| {
                after
                    .strip_prefix(' ')
                    .and_then(|after| after.strip_prefix(operator))
                    .is_some_and(|other| {
                        let length = place_length(other);
                        let (other, rest) = other.split_at(length);
                        let closed = [")", ";", " &&", " ||", " ?"]
                            .iter()
                            .any(|end| rest.starts_with(end));
                        closed
                            && (values
                                .enumerators
                                .iter()
                                .any(|(name, value)| name == other && *value >= 0)
                                || literal_value(other)
                                    .is_some_and(|value| value <= i32::MAX as u64))
                    })
            });
            let switched = labels && before.trim_start() == "switch (" && after.trim_end() == ") {";
            let given = after.starts_with(';')
                && before
                    .trim_start()
                    .strip_suffix(" = ")
                    .is_some_and(|place| {
                        let place = place.rsplit(' ').next().unwrap_or(place);
                        self.place(place).is_some_and(|ty| same(&ty))
                    });
            let passed = after.starts_with([',', ')'])
                && line.tokens.iter().any(|token| {
                    let Some(signature) = called(token)
                        .filter(|&callee| !self.folded(callee))
                        .and_then(|callee| self.callee_signature(callee))
                    else {
                        return false;
                    };
                    let after = token.start as usize + usize::from(token.len);
                    let Some(open) = text.place(after, line) else {
                        return false;
                    };
                    call_arguments(&code, open).is_some_and(|spans| {
                        signature.params.iter().enumerate().any(|(index, (_, ty))| {
                            self.printed_position(&signature, index)
                                .and_then(|position| spans.get(position))
                                .is_some_and(|&(start, end)| {
                                    let argument = &code[start..end];
                                    let lead = argument.len() - argument.trim_start().len();
                                    (start + lead, start + argument.trim_end().len()) == (at, to)
                                        && same(ty)
                                })
                        })
                    })
                });
            if switched || given || passed || alone && compared {
                cut.push((at, from));
            }
        }
        for (from, to) in cut.into_iter().rev() {
            text.remove(line, edits, from, to);
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
    }

    /// The arguments the note at the end of a call's list names as only
    /// possible (`f(a /* rsi=v1, rcx? */)`) that are in the registers of the
    /// prototype's parameters after those the list has: the prototype says
    /// that the callee takes them, and what the register holds at the call is
    /// what it is given. `spans` are the arguments of the list that `close`
    /// ends, the last `numbers` of a System V one in XMM registers. They end
    /// before a register the note leaves out, or one it gives as this
    /// function received it that its header does not declare. With `bytes`
    /// one for a `bool` is shown as the low byte, which is what the callee
    /// reads.
    pub(super) fn possible_arguments(
        &self,
        text: &str,
        after: usize,
        (spans, close): (&[(usize, usize)], usize),
        numbers: usize,
        signature: &Signature,
        bytes: bool,
    ) -> Vec<PossibleArgument> {
        let mut out = Vec::new();
        let from = spans.last().map_or(after + 1, |span| span.1);
        let entries = note_entries(text, after);
        // `/* xmm0=v1? */` with nothing before it: an earlier call returned
        // the number, and nothing wrote XMM0 for this call.
        if self.abi.name == "win64"
            && spans.is_empty()
            && entries
                .first()
                .is_some_and(|&(at, end)| text[at..end].starts_with("xmm0="))
            && !self.returns_first(signature)
        {
            return out;
        }
        // An unknown argument in the list: the places are not known.
        if spans.iter().any(|&(from, to)| more(&text[from..to])) {
            return out;
        }
        let places = self.parameter_registers(signature);
        let win64 = self.abi.name == "win64";
        let is_number = |register: &str| register.starts_with("xmm");
        // The registers of the parameters after those of the list, in the
        // order the text lists them: a System V call has its integers first.
        let open: Vec<(&str, usize)> = if win64 {
            places
                .into_iter()
                .filter(|&(_, index)| index >= spans.len())
                .collect()
        } else {
            let after = |number: bool, listed: usize| {
                places
                    .iter()
                    .copied()
                    .filter(move |(register, _)| {
                        is_number(register) == number && !register.starts_with("stack_")
                    })
                    .skip(listed)
            };
            after(false, spans.len() - numbers)
                .chain(after(true, numbers))
                .collect()
        };
        // What each entry passes: its place in `entries`, whether an XMM
        // register does, where its value is and how the list shows it.
        let mut passed: Vec<(usize, bool, (usize, usize), String)> = Vec::new();
        let mut stopped = [false; 2];
        for (position, &(at, end)) in entries.iter().enumerate() {
            let entry = &text[at..end];
            let (register, value) = entry
                .split_once('=')
                .map_or((entry, None), |(register, value)| (register, Some(value)));
            let number = is_number(register);
            let class = usize::from(number && !win64);
            let next = open
                .iter()
                .filter(|(place, _)| win64 || is_number(place) == number)
                .nth(
                    passed
                        .iter()
                        .filter(|argument| win64 || argument.1 == number)
                        .count(),
                );
            let ty = match next {
                Some(&(place, index)) if place == register && !stopped[class] => {
                    Some(&signature.params[index].1)
                }
                _ => None,
            };
            let size = ty.and_then(|ty| self.size_of(ty));
            // A pointer this function received, for an integer.
            let pointer = |ty: &Ty| matches!(self.strip(ty), Ty::Pointer { .. });
            let integer = value.is_none()
                && ty.is_some_and(|ty| !pointer(ty))
                && self.vars.get(register).is_some_and(|var| pointer(&var.ty));
            let shown = match value {
                Some(value) => Some(self.display(value)),
                None => self.declares(register).then(|| self.display(register)),
            };
            if let (Some(size), Some(shown)) = (size, shown) {
                // A `bool` parameter is what the low byte says.
                let byte = |ty: &Ty| {
                    bytes
                        && self.truth_type(ty)
                        && match value {
                            Some(value) => {
                                self.integer_widths.get(value) != Some(&1)
                                    && !self.is_byte(&shown)
                                    && literal_value(value).is_none_or(|value| value > 0xff)
                            }
                            None => (self.vars.get(register))
                                .is_none_or(|own| self.size_of(&own.ty) != Some(1)),
                        }
                };
                // The bits of a register the text has no number for.
                let label = if let Some(ty) = ty.filter(|ty| byte(ty)) {
                    let address = if integer { "(uint64_t)" } else { "" };
                    format!("{}(uint8_t){address}", self.enum_cast(ty))
                } else if number && !self.holds_number(value.unwrap_or(register), size) {
                    format!("/*{register}*/ ")
                } else if integer {
                    "(uint64_t)".to_owned()
                } else {
                    String::new()
                };
                let start = value.map_or(at, |value| end - value.len());
                let text = match value {
                    Some(_) => (label, shown),
                    None => (label + &shown, String::new()),
                };
                passed.push((position, number, (start, end), text.0 + &text.1));
            } else {
                // Only what follows in the other registers may still pass.
                stopped[class] = true;
            }
        }
        let edit = |from: usize, to: usize, new: String| LineEdit {
            start: from,
            end: to,
            was: text[from..to].to_owned(),
            text: new,
            kind: "argument",
        };
        let first = passed.iter().enumerate().all(|(at, entry)| at == entry.0);
        if first && (win64 || numbers == 0 || passed.iter().all(|entry| entry.1)) {
            // The note's first entries become arguments where they stand, and
            // the rest stays a note.
            let mut start = from;
            for (position, number, (value, end), shown) in &passed {
                let (at, _) = entries[*position];
                let comma = if start == after + 1 { "" } else { ", " };
                let kept = *value > at;
                let own = &text[*value..*end];
                let (to, new) = if kept {
                    // The value stays with what else changes in it.
                    let label = shown.strip_suffix(&self.display(own)).unwrap_or("");
                    (*value, format!("{comma}{label}"))
                } else {
                    (*end, format!("{comma}{shown}"))
                };
                out.push(PossibleArgument {
                    integer: (!number && kept).then_some((*value, *end)),
                    edits: vec![edit(start, to, new)],
                });
                start = *end;
            }
            let rest = passed.len() < entries.len();
            if let Some(last) = out.last_mut() {
                last.edits.push(if rest {
                    edit(start, start + ", ".len(), " /* ".to_owned())
                } else {
                    edit(start, close, String::new())
                });
            }
            return out;
        }
        // Otherwise the note stays, and the list repeats what it passes: the
        // integers in front of the numbers, which end it.
        let integers = spans.len() - numbers;
        let front = match integers.checked_sub(1) {
            Some(last) => spans[last].1,
            None => after + 1,
        };
        for number in [false, true] {
            let place = if number { from } else { front };
            let mut listed = !spans.is_empty() && (place != after + 1 || number);
            for (_, _, _, shown) in passed.iter().filter(|entry| entry.1 == number) {
                let new = match (listed, spans.is_empty()) {
                    (true, _) => format!(", {shown}"),
                    (false, true) => format!("{shown} "),
                    (false, false) => format!("{shown}, "),
                };
                listed |= spans.is_empty();
                out.push(PossibleArgument {
                    integer: None,
                    edits: vec![edit(place, place, new)],
                });
            }
        }
        out
    }

    /// Whether a function with this prototype that leaves XMM0 alone returns
    /// its first argument: a `float` or `double` of one size, in and out.
    /// Any other that leaves it alone ignores the number, and with `/LTCG`
    /// cl then does not load it: XMM0 holds what it held before.
    fn returns_first(&self, signature: &Signature) -> bool {
        let first = signature.params.first().and_then(|(_, ty)| self.number(ty));
        first.is_some() && first == signature.ret.as_ref().and_then(|ty| self.number(ty))
    }

    /// Whether the header shown declares the parameter in `register`.
    pub(super) fn declares(&self, register: &str) -> bool {
        if self.stored_params.is_empty() {
            self.header_params.iter().any(|name| name == register)
        } else {
            self.typed_params.contains(&register)
        }
    }

    /// Whether the text names `register`, a parameter of the stored header
    /// that the prototype does not have, only as arguments of direct calls
    /// that nothing shows the callee to take ([`Self::takes_argument`]).
    pub(super) fn only_guessed(&self, lines: &[SourceLine], register: &str) -> bool {
        self.dropped_params.iter().any(|name| name == register)
            && self.forwarded_only.get(register) == Some(&true)
            && lines
                .iter()
                .filter(|line| !line.text.starts_with("//") && !line.text.ends_with(") {"))
                .all(|line| {
                    line.tokens
                        .iter()
                        .filter(|token| token.kind == TokenKind::Param)
                        .map(|token| (token.start as usize, usize::from(token.len)))
                        .filter(|&(at, len)| line.text.get(at..at + len) == Some(register))
                        .all(|(at, _)| !self.takes_argument(line, at))
                })
    }

    /// Whether the callee of the call on `line` with a whole argument at
    /// `at` is known to take it: its prototype has a parameter in the
    /// register, or its code reads as many. One the text marks as a guess
    /// (`/*?*/`, `/* rdx=v1? */`) is not.
    fn takes_argument(&self, line: &SourceLine, at: usize) -> bool {
        let text = line.text.as_str();
        // The innermost call around it.
        let call = line
            .tokens
            .iter()
            .filter(|token| matches!(token.kind, TokenKind::Function | TokenKind::Import))
            .filter_map(|token| {
                let after = token.start as usize + usize::from(token.len);
                let (spans, close) = argument_list(text, after)?;
                (after < at && at < close).then_some((after, token, spans))
            })
            .max_by_key(|call| call.0);
        let Some((_, token, spans)) = call else {
            return true;
        };
        let Some(position) = spans.iter().position(|&(from, to)| from <= at && at < to) else {
            // In the note that ends the list.
            return false;
        };
        let argument = |index: usize| text[spans[index].0..spans[index].1].trim();
        if argument(position).contains("/*?*/") {
            return false;
        }
        let Some(EntityRef::Address { address }) = token.entity else {
            return false;
        };
        let callee = self.bound_callees.get(&address).copied().unwrap_or(address);
        let is_number = |index: usize| {
            ["/*xmm", "/*float*/", "/*double*/", "xmm"]
                .iter()
                .any(|form| argument(index).starts_with(form))
        };
        // Microsoft x64 counts every argument; System V each class alone.
        let number = is_number(position);
        let place = if self.abi.name == "win64" {
            position
        } else {
            (0..position)
                .filter(|&index| is_number(index) == number)
                .count()
        };
        let reads = self.callee_reads(callee, 0..0, false);
        match flow::Stated::signature(self, callee) {
            Some(signature) => {
                let arrives = if number {
                    format!("xmm{place}")
                } else {
                    match store::argument_registers(&self.abi).get(place) {
                        Some(register) => (*register).to_owned(),
                        None => return true,
                    }
                };
                self.parameter_registers(&signature)
                    .iter()
                    .any(|(register, _)| *register == arrives)
                    || reads.is_some_and(|reads| reads.count > signature.params.len())
            }
            None => reads.is_some_and(|reads| reads.count > place),
        }
    }

    /// Whether `value`, which the text gives an XMM register, is a number of
    /// `size` bytes: not the register's bits.
    pub(super) fn holds_number(&self, value: &str, size: u64) -> bool {
        let bits = if size == 4 {
            "__float_from_bits("
        } else {
            "__double_from_bits("
        };
        value.starts_with(bits)
            || operand::number(value) == Some(0)
            || self
                .decls
                .get(value)
                .is_some_and(|decl| decl.number == Some(size))
            || value.starts_with("xmm")
                && self.typed_params.contains(&value)
                && self.vars.get(value).is_some_and(|var| {
                    matches!(
                        self.strip(&var.ty),
                        Ty::Base {
                            encoding: Encoding::Float,
                            size: own,
                            ..
                        } if u64::from(own) == size
                    )
                })
    }

    /// The comment that names the registers of the arguments the call of
    /// `callee` in `line`, listed from `after` on, passes past the parameters
    /// of its prototype `signature`, where the readable view leaves them out
    /// as a guess: a PDB gives the only function at the address that
    /// prototype, without `...`, and the function shown
    /// wrote none of the registers for the call
    /// (`crate::decompile::call_leftovers`), nor, where the list ends in `?`
    /// (more the callee may take), any after them. None where one is on the
    /// stack and more than its place says that it is an argument.
    pub(super) fn beyond(
        &self,
        (callee, line): (u64, &SourceLine),
        after: usize,
        signature: &Signature,
    ) -> Option<String> {
        let entry = self
            .set
            .get(store::SIGNATURE, &annotations::address_key(callee));
        let stated = match entry {
            Some(entry) => {
                let value = store::unpack(&entry.value);
                (value["one_prototype"] == true || self.runtime_routine(callee, signature))
                    && value["source"] == store::DEBUG_INFO
                    // `void f(void)` is said of every routine in assembly, one
                    // that hands its registers on (`_guard_dispatch_icall`)
                    // included.
                    && !(value["assembly"] == true && signature.params.is_empty())
            }
            None => self.public_prototype(callee).as_ref() == Some(signature),
        };
        if !stated {
            return None;
        }
        let sites = direct_sites(line);
        let name = self.function_label(callee).unwrap_or_default();
        let callee = (flow::Called::Function(callee), name.as_str());
        self.past(&line.text, &sites, callee, after, signature)
    }

    /// How many arguments the function at `callee` takes, `this` and the
    /// pointer to a result in memory among them, where a PDB states it: by its
    /// record of the function, if every function it names there has that
    /// prototype, or by the one public name. Not a variadic one, nor one in
    /// assembly.
    fn stated_count(&self, callee: u64) -> Option<usize> {
        let signature = self.stated_signature(callee)?;
        let hidden = self.hidden_return(&signature).ok()?;
        (!signature.variadic).then(|| signature.params.len() + usize::from(hidden.is_some()))
    }

    /// The prototype [`Self::stated_count`] counts in, variadic or not.
    fn stated_signature(&self, callee: u64) -> Option<Signature> {
        let entry = (self.set).get(store::SIGNATURE, &annotations::address_key(callee));
        match entry {
            Some(entry) => {
                let value = store::unpack(&entry.value);
                let alone = value["one_prototype"] == true
                    && value["source"] == store::DEBUG_INFO
                    && value["assembly"] != true;
                alone.then(|| flow::Stated::signature(self, callee))?
            }
            None => self.public_prototype(callee),
        }
    }

    /// The argument registers a call that goes `to` there hands over, bits as in
    /// `BodyReads::direct`: those past the named parameters to a function whose
    /// prototype ends in `...`, of any other its code says; through a pointer by
    /// the type a PDB gives the global there, a table or a structure that holds
    /// the pointer included. `None` where that is not known.
    fn stated_taken(&self, to: Destination) -> Option<u32> {
        let slot = match to {
            Destination::Function(callee) => {
                const REGISTERS: usize = 4;
                let signature = self.stated_signature(callee)?;
                let named = (self.hidden_return(&signature))
                    .map(|hidden| signature.params.len() + usize::from(hidden.is_some()))
                    .unwrap_or(0);
                let open = (named..REGISTERS).fold(0, |all, at| all | 1 << at);
                return (signature.variadic).then_some(open | open << FLOAT_READS_SHIFT);
            }
            Destination::Slot(slot) => slot,
            Destination::Unknown => return None,
        };
        let (&start, global) = self.globals.range(..=slot).next_back()?;
        let offset = slot - start;
        (offset < global.whole).then(|| self.taken_through(&global.ty, offset, 0))?
    }

    /// See [`Self::stated_taken`]: what any of the pointers `offset` bytes into
    /// a `ty` takes, which are several in a union; `None` where one is of no
    /// type that says so.
    fn taken_through(&self, ty: &Ty, offset: u64, depth: usize) -> Option<u32> {
        const REGISTERS: usize = 4;
        const MAX_DEPTH: usize = 16;
        if depth > MAX_DEPTH {
            return Some(u32::MAX);
        }
        match self.strip(ty) {
            Ty::Pointer { to, .. } if offset == 0 => {
                let Ty::Function(signature) = self.strip(&to) else {
                    return None;
                };
                if signature.variadic {
                    return Some(u32::MAX);
                }
                // A result in memory goes by an address in the first register.
                // Where it is not known to, the registers of both count.
                let hidden = self.hidden_return(&signature);
                let taken = |hidden: bool| {
                    let numbers = signature.params.iter().map(|(_, ty)| self.floating(ty));
                    ((hidden.then_some(false).into_iter())
                        .chain(numbers)
                        .take(REGISTERS)
                        .enumerate())
                    .map(|(at, number)| {
                        1 << at
                            + if number {
                                FLOAT_READS_SHIFT as usize
                            } else {
                                0
                            }
                    })
                    .fold(0, |all, one: u32| all | one)
                };
                Some(match hidden {
                    Ok(hidden) => taken(hidden.is_some()),
                    Err(()) => taken(false) | taken(true),
                })
            }
            Ty::Array { of, .. } => {
                let size = self.size_of(&of).filter(|&size| size > 0)?;
                self.taken_through(&of, offset % size, depth + 1)
            }
            ty @ Ty::Named { .. } => (self.aggregate(&ty)?.fields.iter())
                .filter(|field| field.offset <= offset)
                .filter(|field| {
                    let size = self.size_of(&field.ty);
                    size.is_none_or(|size| offset - field.offset < size)
                })
                .map(|field| self.taken_through(&field.ty, offset - field.offset, depth + 1))
                .reduce(|all, one| Some(all? | one?))?,
            _ => None,
        }
    }

    /// The `?` that ends the list at `after` of `text`, with the comma before
    /// it, where the direct call of `callee` shows an argument for each
    /// parameter of the prototype a PDB states ([`Self::stated_count`]) and the
    /// callee's code is seen to take no more. One that stands for a value the
    /// caller did put somewhere (`? /* stack argument not shown */`) stays.
    pub(super) fn surplus_mark(
        &self,
        text: &str,
        after: usize,
        callee: u64,
    ) -> Option<(usize, usize)> {
        let (spans, close) = argument_list(text, after)?;
        let ((from, to), listed) = spans.split_last()?;
        let bare = |&(from, to): &(usize, usize)| text[from..to].trim();
        if text[*from..*to].trim() != "?"
            || !text[*to..close].trim().is_empty()
            || (listed.iter().map(bare)).any(|one| one.is_empty() || one.contains('?') && more(one))
        {
            return None;
        }
        let count = self
            .stated_count(callee)
            .filter(|&count| count == listed.len())?;
        self.neighbours?
            .takes_none_past(callee, self.abi.name, count, &|to| self.stated_taken(to))
            .then(|| (listed.last().map_or(*from, |last| last.1), close))
    }

    /// The arguments the direct call of `callee` lists past the parameters of
    /// `signature`, its prototype, with the comma before them: what was in
    /// their registers, where a PDB states that prototype
    /// ([`Self::stated_count`]), the callee's code is seen to take no more,
    /// and the function put none of them there for the call
    /// (`crate::decompile::call_leftovers`): a source may call it through a
    /// cast, and the linker may give one name to functions of the same code.
    /// They stay where one of them is more than a value (a load, a call, an
    /// assignment), where the text says of one that it is not shown, and with
    /// a prototype that has a structure by value.
    pub(super) fn surplus_values(
        &self,
        line: &SourceLine,
        after: usize,
        callee: u64,
        signature: &Signature,
    ) -> Option<(usize, usize)> {
        let text = line.text.as_str();
        let count = self.stated_count(callee)?;
        let (spans, close) = argument_list(text, after)?;
        let extra = spans.get(count..).filter(|extra| !extra.is_empty())?;
        let from = match count {
            0 => spans[0].0,
            kept => spans[kept - 1].1,
        };
        let bare = |&(from, to): &(usize, usize)| text[from..to].trim();
        let (last, before) = extra.split_last()?;
        let value = |one: &(usize, usize)| pure_argument(bare(one));
        if !(value(last) || bare(last) == "?" && !before.is_empty())
            || !before.iter().all(value)
            || text[from..close].contains("not shown")
        {
            return None;
        }
        // The note after the list may name a register of a parameter.
        let registers = store::argument_registers(&self.abi);
        let mut end = match bare(last) {
            "?" => registers.len().max(spans.len()),
            _ => spans.len(),
        };
        let mut floats = 0u8;
        for (position, &(from, to)) in spans.iter().enumerate().skip(count) {
            if numeric(&text[from..to]) {
                floats |= 1u8.checked_shl(u32::try_from(position).ok()?)?;
            }
        }
        let noted = !text[last.1..close].trim().is_empty();
        let entries = note_entries(text, after);
        if noted && entries.is_empty() {
            return None;
        }
        for (from, to) in entries {
            let name = text[from..to].split('=').next()?;
            let place = match name.strip_prefix("xmm") {
                Some(number) => {
                    let place = number.parse().ok()?;
                    floats |= 1u8.checked_shl(u32::try_from(place).ok()?)?;
                    place
                }
                None => registers.iter().position(|register| *register == name)?,
            };
            if place < count {
                return None;
            }
            end = end.max(place + 1);
        }
        let by_value = |ty: &Ty| {
            matches!(
                self.strip(ty),
                Ty::Named {
                    kind: DefKind::Struct | DefKind::Union,
                    ..
                }
            )
        };
        if signature.params.iter().any(|(_, ty)| by_value(ty))
            || words(&text[from..close]).any(|(_, word)| self.left_alone.contains(word))
        {
            return None;
        }
        let neighbours = self.neighbours.filter(|_| self.abi.name == "win64")?;
        (neighbours.takes_none_past(callee, self.abi.name, count, &|to| self.stated_taken(to))
            && neighbours.left_over(
                self.entry,
                &direct_sites(line),
                flow::Called::Function(callee),
                count..end,
                floats,
            ))
        .then_some((from, close))
    }

    /// Which variables of `function`, the whole text, nothing but arguments
    /// that [`Self::surplus_values`] leaves out read: without them the lines
    /// that give such a variable its value would stand there for nobody, so
    /// those arguments stay. The readable view leaves such lines out itself.
    pub(super) fn plan_left_alone(&mut self, function: &[SourceLine]) {
        self.left_alone.clear();
        if self.neighbours.is_none_or(|near| near.readable()) {
            return;
        }
        let mut gone: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
        for (index, line) in function.iter().enumerate() {
            for token in &line.tokens {
                let Some(address) = called(token) else {
                    continue;
                };
                let callee = if flow::Stated::signature(self, address).is_some() {
                    address
                } else {
                    self.bound_callees.get(&address).copied().unwrap_or(address)
                };
                let after = token.start as usize + usize::from(token.len);
                let range = flow::Stated::signature(self, callee)
                    .and_then(|known| self.surplus_values(line, after, callee, &known));
                if let Some(range) = range {
                    gone.entry(index).or_default().push(range);
                }
            }
        }
        if gone.is_empty() {
            return;
        }
        let locals: HashSet<&str> = (function.iter())
            .flat_map(|line| line.tokens.iter().map(move |token| (line, token)))
            .filter(|(_, token)| token.kind == TokenKind::Local)
            .filter_map(|(line, token)| {
                let start = token.start as usize;
                line.text.get(start..start + usize::from(token.len))
            })
            .collect();
        let mut left: HashSet<String> = HashSet::new();
        let mut read: HashSet<&str> = HashSet::new();
        for (index, line) in function.iter().enumerate() {
            if line.text.starts_with("//") {
                continue;
            }
            let out = gone.get(&index).map_or(&[][..], Vec::as_slice);
            let (named, given) = given_names(&line.text);
            for (at, word) in words(&line.text).filter(|(_, word)| locals.contains(word)) {
                if out.iter().any(|&(from, to)| from <= at && at < to) {
                    left.insert(word.to_owned());
                } else if !named.contains(&at) && given != Some(word) {
                    read.insert(word);
                }
            }
        }
        left.retain(|name| !read.contains(name.as_str()));
        self.left_alone = left;
    }

    /// Puts those of `surplus`, each with its line, back into the text `lines`
    /// shows with `edits` that name a variable nothing shown reads: the edits
    /// of a line may have taken out the reader [`Self::plan_left_alone`]
    /// counted (an index shown as the element it reaches).
    pub(super) fn keep_left_alone(
        &self,
        lines: &[SourceLine],
        surplus: &mut Vec<(usize, Surplus)>,
        edits: &mut [Vec<LineEdit>],
    ) {
        if surplus.is_empty() {
            return;
        }
        let given: HashSet<&str> = (lines.iter())
            .flat_map(|line| {
                let (named, _) = given_names(&line.text);
                words(&line.text).filter(move |(at, _)| named.contains(at))
            })
            .map(|(_, word)| word)
            .collect();
        let texts = shown_texts(lines, edits);
        let mut read: HashSet<&str> = HashSet::new();
        for text in texts.iter().filter(|text| !text.starts_with("//")) {
            let (named, given) = given_names(text);
            read.extend(
                words(text)
                    .filter(|(at, word)| !named.contains(at) && given != Some(word))
                    .map(|(_, word)| word),
            );
        }
        surplus.retain_mut(|(index, ((from, to), within))| {
            let alone = words(&lines[*index].text[*from..*to]).any(|(_, word)| {
                given.contains(word) && !read.contains(self.display(word).as_str())
            });
            let edits = &mut edits[*index];
            let gone =
                |edit: &LineEdit| (edit.start, edit.end, edit.kind) == (*from, *to, "argument");
            let Some(at) = edits.iter().position(gone).filter(|_| alone) else {
                return true;
            };
            edits.remove(at);
            edits.append(within);
            edits.sort_by_key(|edit| (edit.start, edit.end));
            false
        });
    }

    /// [`Self::beyond`] of a call in `text` whose `callee` is known to have
    /// the prototype `signature`, under the name it has there.
    pub(super) fn past(
        &self,
        text: &str,
        sites: &[u64],
        (callee, name): (flow::Called, &str),
        after: usize,
        signature: &Signature,
    ) -> Option<String> {
        let spans = call_arguments(text, after)?;
        // Those after the list are named too: each may be the one meant.
        let (listed, open) = listed_arguments(text, after)?;
        let positions = signature.params.len()..if open { listed.max(4) } else { listed };
        let neighbours = self
            .neighbours
            .filter(|neighbours| neighbours.readable() && self.abi.name == "win64")?;
        if signature.variadic {
            return None;
        }
        // A stack slot that holds what a caller of this function left in a
        // register every function preserves is where the function saved the
        // register: no code has a use for the value.
        let saved = |position: usize| {
            let argument = spans.get(position).map(|&(from, to)| text[from..to].trim());
            let argument = argument.map(|one| one.strip_prefix("/*?*/ ").unwrap_or(one));
            argument.filter(|argument| PRESERVED.contains(argument))
        };
        // One whose place alone speaks for it, where the callee's code is not
        // seen to read it, is a local variable the function keeps there.
        let placed = |position: usize| {
            spans
                .get(position)
                .is_some_and(|&(from, to)| text[from..to].trim().starts_with("/*?*/ "))
        };
        let positions = match positions.end {
            0..=4 => positions,
            _ if (positions.start.max(4)..positions.end)
                .all(|at| saved(at).is_some() || placed(at)) =>
            {
                positions.start..4.max(positions.start)
            }
            _ => return None,
        };
        let stack: Vec<String> = (4..spans.len())
            .filter(|&at| at >= signature.params.len())
            .filter_map(|at| match saved(at) {
                Some(name) => Some(format!("stack {name}")),
                None => placed(at).then(|| "stack".to_owned()),
            })
            .collect();
        // A position whose argument is printed as a number is in an XMM
        // register, as far as the text knows.
        let floats = positions
            .clone()
            .filter(|&position| {
                spans
                    .get(position)
                    .is_some_and(|&(from, to)| numeric(&text[from..to]))
            })
            .fold(0u8, |mask, position| mask | 1 << position);
        // The note after the list names registers of either kind.
        let mut noted = 0u8;
        for (from, to) in note_entries(text, after) {
            if let Some(entry) = text[from..to].strip_prefix("xmm") {
                let number = entry.split('=').next()?.parse().ok()?;
                if !positions.contains(&number) {
                    return None;
                }
                noted |= 1 << number;
            }
        }
        let floats = floats | noted;
        if !neighbours.left_over(self.entry, sites, callee, positions.clone(), floats) {
            return None;
        }
        let names = store::argument_registers(&self.abi);
        let names: Vec<String> = positions
            .map(|position| {
                if floats & (1 << position) != 0 {
                    Some(format!("xmm{position}"))
                } else {
                    names.get(position).map(ToString::to_string)
                }
            })
            .chain(stack.into_iter().map(Some))
            .collect::<Option<_>>()?;
        // The name as the text has it, cut where a comment would end.
        let callee = name.split("*/").next().unwrap_or_default();
        let note = format!("{BEYOND}{} of {callee} */", names.join(", "));
        // `f(/*~ also rcx of f */)`, `f(x /*~ also rdx of f */)`
        let space = if signature.params.is_empty() { "" } else { " " };
        (!names.is_empty()).then(|| format!("{space}{note}"))
    }

    /// Whether `signature` is one of a function that returns nothing. DWARF
    /// written without types (`-g1`) says `void f(void)` of every function,
    /// so there one without parameters is no word on the result.
    pub(super) fn gives_nothing(&self, signature: &Signature) -> bool {
        matches!(signature.ret, None | Some(Ty::Void))
            && (self.abi.name == "win64" || !signature.params.is_empty())
    }

    /// The code of `lines`, a `return` of a function that returns a `bool`
    /// as [`Self::bool_return`] shows it: the bits above AL are no result,
    /// and what `(v1 & 0xffffffffffffff00) | 0` has of `v1` is not read.
    pub(super) fn result_codes(&self, lines: &[SourceLine]) -> Vec<Option<String>> {
        lines
            .iter()
            .map(|line| {
                let mut edits = Vec::new();
                self.bool_return(&line.text, &mut edits);
                operand::code(&edited_line(line, &edits))
            })
            .collect()
    }

    /// Whether `edits` leave out of the line `text` what
    /// [`Self::result_codes`] took for not read.
    pub(super) fn byte_returned(&self, text: &str, edits: &[LineEdit]) -> bool {
        let mut alone = Vec::new();
        self.bool_return(text, &mut alone);
        alone.iter().filter(|cut| cut.start < cut.end).all(|cut| {
            edits
                .iter()
                .any(|edit| (edit.start, edit.end) == (cut.start, cut.end))
        })
    }

    /// The lines of `function` that give a variable what a function
    /// returning nothing left in RAX, where nothing reads the variable
    /// before it gets another value: the call stands alone. So does any other
    /// call of a function that is `void` itself: the text kept the value for a
    /// return that gives none.
    pub(super) fn plan_void_results(&mut self, function: &[SourceLine], void: bool) {
        self.void_calls.clear();
        self.void_values.clear();
        let mut codes: Vec<Option<String>> = Vec::new();
        for (index, line) in function.iter().enumerate() {
            // Where the names of the callees that return nothing stand.
            let nothing: Vec<usize> = (line.tokens.iter())
                .filter_map(|token| {
                    let start = token.start as usize;
                    called(token)
                        .filter(|_| line.text[..start].contains(" = "))
                        .and_then(|address| {
                            let signature = self.callee_signature(address)?;
                            (matches!(signature.ret, None | Some(Ty::Void))
                                && !self.is_library_copy(address, &signature))
                            .then_some(start)
                        })
                })
                .collect();
            if nothing.is_empty() && !(void && line.text.contains(" = ")) {
                continue;
            }
            if codes.is_empty() {
                codes = self.result_codes(function);
            }
            let unread = self
                .unread_value(function, &codes, index, void)
                // Another such call on the line is read there.
                .filter(|((_, value), _)| nothing.iter().all(|start| start == value));
            match unread {
                Some((range, true)) => {
                    self.void_calls.insert(index, range);
                }
                // Other lines need the declaration.
                Some((_, false)) if !nothing.is_empty() => {
                    self.void_values.insert(index);
                }
                _ => {}
            }
        }
    }

    /// The range of `v = ` before the call that is the whole value of line
    /// `index`, where nothing reads that value of `v` and no other line needs
    /// it declared there.
    pub(super) fn unread_result(
        &self,
        function: &[SourceLine],
        codes: &[Option<String>],
        index: usize,
        void: bool,
    ) -> Option<(usize, usize)> {
        let (range, goes) = self.unread_value(function, codes, index, void)?;
        goes.then_some(range)
    }

    /// The range of `v = ` before the call that is the whole value of line
    /// `index`, where nothing reads that value of `v`, and whether it can go:
    /// not where it declares `v` for other lines.
    fn unread_value(
        &self,
        function: &[SourceLine],
        codes: &[Option<String>],
        index: usize,
        void: bool,
    ) -> Option<((usize, usize), bool)> {
        let code = codes[index].as_deref()?;
        let steps = own::moves(code);
        let [step] = steps.as_slice() else {
            return None;
        };
        let name = &code[step.place.0..step.place.1];
        // `f(x) /* arguments inferred */`
        let end = step.value.0 + code[step.value.0..step.value.1].trim_end().len();
        if !own::is_value(name) || !self.is_call(&function[index], code, step.value.0, end) {
            return None;
        }
        let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        let innermost = |order: &Order, line: usize| {
            order
                .blocks
                .iter()
                .copied()
                .filter(|&(open, close)| open <= line && line < close)
                .max_by_key(|&(open, _)| open)
        };
        let named = |code: &str| -> Vec<(usize, usize)> {
            code.match_indices(name)
                .map(|(at, _)| (at, at + name.len()))
                .filter(|&(at, end)| {
                    let bytes = code.as_bytes();
                    !(at > 0 && word(bytes[at - 1])) && !bytes.get(end).is_some_and(|&b| word(b))
                })
                .collect()
        };
        // `if (v->a) v = f(v);` reads the variable before the call gives it a
        // value; only a way back to the line reads it after.
        let mut around = false;
        if named(code).len() > 1 {
            // Another statement of the line, or the line is a loop.
            let looped = ["while", "for", "do"].iter().any(|keyword| {
                code.trim_start()
                    .strip_prefix(keyword)
                    .is_some_and(|rest| rest.starts_with([' ', '(']))
            });
            if looped || named(code).iter().any(|place| place.0 >= step.value.1) {
                return None;
            }
            let order = Order::new(codes);
            let mut blocks = order.blocks.iter().zip(&order.loops);
            around = order.jumps
                || blocks
                    .any(|(&(open, close), &looped)| looped && (open..=close).contains(&index));
        }
        // The call is given what the variable held, or its address is
        // known: `v` may be read without its name.
        let address = format!("&{name}");
        if codes.iter().flatten().any(|code| {
            code.match_indices(&address).any(|(at, _)| {
                !code
                    .as_bytes()
                    .get(at + address.len())
                    .is_some_and(|&b| word(b))
            })
        }) {
            return None;
        }
        // How a line names it: not at all or without reading it, as the
        // place of a value, or any other way.
        let mut others = false;
        let mut reads: Vec<usize> = Vec::new();
        let mut writes: Vec<usize> = Vec::new();
        for (at, code) in codes.iter().enumerate() {
            let code = code.as_deref()?;
            let places = named(code);
            if places.is_empty() || at == index {
                continue;
            }
            // The value a `void` function's text still returns: `return;`. Not
            // that of `if (v1 == 0) return v1;`, which reads it too.
            if void
                && places.len() == 1
                && return_keyword(code).is_some_and(|keyword| {
                    code[keyword + "return".len()..]
                        .trim()
                        .trim_end_matches(';')
                        == name
                })
            {
                continue;
            }
            others = true;
            let step = own::moves(code)
                .into_iter()
                .find(|step| places.contains(&step.place));
            if let Some(step) = step
                && places.len() == 1
            {
                // `v = x;`, not under a condition on its line.
                if step.declares || code.trim_start().starts_with(&format!("{name} = ")) {
                    writes.push(at);
                }
            } else if !own::declares(code, name) {
                reads.push(at);
            }
        }
        if around {
            reads.push(index);
        }
        if !reads.is_empty() && !unread_after(function, index, &reads, &writes) {
            // Only the order of the lines says that no way leads back.
            if around {
                return None;
            }
            let order = Order::new(codes);
            reads.retain(|&read| !order.only_before(codes, index, read));
            if order.jumps && !reads.is_empty() {
                return None;
            }
            // The next value every way from here comes to: in a block around
            // the call, with nothing between that leaves the block for a
            // place behind it.
            let next = writes.iter().copied().find(|&write| {
                write > index
                    && innermost(&order, write)
                        .is_none_or(|(open, close)| (open..close).contains(&index))
                    && !codes[index..write].iter().any(|code| {
                        code.as_deref().is_none_or(|code| {
                            ["break", "continue", "switch ("]
                                .iter()
                                .any(|jump| code.contains(jump))
                                || code.trim_start().starts_with("case ")
                                || code.trim_start().starts_with("default:")
                        })
                    })
            });
            // A value given in a block around the read, between the call and
            // it, is the one read: only a `case` leads past it. So is one
            // before the read where the next round of every loop that leads
            // back to it gives that value again.
            let again = |write: usize, read: usize| {
                let blocks = order.blocks.iter().zip(&order.loops);
                let mut loops = blocks
                    .filter(|&(_, &looped)| looped)
                    .map(|(block, _)| block);
                read < index
                    && loops.all(|&(open, close)| {
                        let around = |line: usize| (open..=close).contains(&line);
                        !(around(index) && around(read)) || around(write)
                    })
            };
            reads.retain(|&read| {
                !writes.iter().any(|&write| {
                    ((index + 1..read).contains(&write) || write < read && again(write, read))
                        && innermost(&order, write)
                            .is_none_or(|(open, close)| (open..close).contains(&read))
                        && !codes[write..read].iter().any(|code| {
                            code.as_deref().is_none_or(|code| {
                                let code = code.trim_start();
                                code.starts_with("case ") || code.starts_with("default:")
                            })
                        })
                })
            });
            let read =
                reads.iter().any(|&read| match next {
                    Some(next) => {
                        (index..=next).contains(&read) && order.reaches(codes, index, read)
                            || order.blocks.iter().zip(&order.loops).any(
                                |(&(open, close), &looped)| {
                                    looped
                                        && (open..=close).contains(&index)
                                        && (open..=close).contains(&read)
                                        && !(open..=close).contains(&next)
                                },
                            )
                    }
                    None => order.reaches(codes, index, read),
                });
            if read {
                return None;
            }
        }
        let start = code.len() - code.trim_start().len();
        // `if (c) v = f();` keeps its condition.
        let from = if step.declares { start } else { step.place.0 };
        Some(((from, step.value.0), !(step.declares && others)))
    }

    /// The lines of `function` that call a function declared to return a
    /// `float` or a `double` and whose next line reads just that out of
    /// XMM0, where nothing reads what the text has the call leave in RAX:
    /// `f(x);` and `double v2 = _mm_cvtsd_f64((__m128d)__result_xmm0());` are
    /// `double v2 = f(x);`. The declaration says that the callee returns the
    /// scalar, also where other code reads more of the register. `void`: the
    /// function itself returns nothing.
    pub(super) fn plan_float_results(&mut self, function: &[SourceLine], void: bool) {
        self.float_calls.clear();
        let mut codes: Vec<Option<String>> = Vec::new();
        for (index, pair) in function.windows(2).enumerate() {
            let whole = self.number_from_xmm0(&pair[1].text);
            let read = whole.as_ref().map(|(place, size)| (place.as_str(), *size));
            let Some((place, size)) = read.or_else(|| read_from_xmm0(&pair[1].text)) else {
                continue;
            };
            let text = pair[0].text.as_str();
            let indent = text.len() - text.trim_start().len();
            // Another result of the call would be read behind the number.
            if !pair[1].text[..indent.min(pair[1].text.len())]
                .trim()
                .is_empty()
                || pair[1].text[indent..].starts_with(' ')
                || function
                    .get(index + 2)
                    .is_some_and(|next| next.text.contains("__result_"))
            {
                continue;
            }
            if codes.is_empty() {
                codes = self.result_codes(function);
            }
            let Some(code) = codes[index].as_deref() else {
                continue;
            };
            let range = if own::moves(code).is_empty() {
                Some((indent, indent))
            } else {
                self.unread_result(function, &codes, index, void)
            };
            let Some((from, to)) = range.filter(|&(from, _)| from == indent) else {
                continue;
            };
            if !self.returns_scalar(&pair[0], code, to, size) {
                continue;
            }
            let (declared, name) = place
                .rsplit_once(' ')
                .map_or(("", place), |(ty, name)| (ty, name));
            let space = if declared.is_empty() { "" } else { " " };
            let given = format!("{declared}{space}{} = ", self.display(name));
            self.float_calls.insert(index, (from, to, given));
        }
    }

    /// What `signature` says a call returns, where `size` bytes of XMM0 are
    /// read after it.
    fn stated(&self, signature: &Signature, size: u64) -> Gives {
        match signature.ret {
            // The PDB calls routines in assembly `void`.
            None | Some(Ty::Void) => Gives::Unknown,
            _ if self.float_result(signature) == Some(size) => Gives::Number,
            _ => Gives::Other,
        }
    }

    /// What the call in the last of `lines`, which `edits` show, is known to
    /// return, where the next line reads a `float` or `double` of `size` bytes
    /// out of XMM0: every place that writes the two as one asks this.
    fn call_gives(&self, lines: &[SourceLine], size: u64, edits: &[LineEdit]) -> Gives {
        let Some((line, above)) = lines.split_last() else {
            return Gives::Unknown;
        };
        let text = line.text.as_str();
        let start = call_start(text);
        let Some(end) = callee_end(text, start) else {
            return Gives::Unknown;
        };
        let inside = |token: &&crate::decompile::tokens::Token| {
            (start..end).contains(&(token.start as usize))
        };
        // `f(s)`, and `(*f /* inferred function start */)(s)` of a jump.
        let addresses =
            (line.tokens.iter().filter(inside)).filter_map(|token| match token.entity {
                Some(EntityRef::Address { address }) => Some((token, address)),
                _ => None,
            });
        let mut global = None;
        for (token, address) in addresses {
            if let Some(gives) = self.function_gives(address, size) {
                return gives;
            }
            let name = &text[token.start as usize..][..usize::from(token.len)];
            if token.kind == TokenKind::Import
                && let Some(number) = self.imported_number(name)
            {
                return if number == size {
                    Gives::Number
                } else {
                    Gives::Other
                };
            }
            if called(token).is_some() || !made_up(name) {
                return Gives::Unknown;
            }
            global = Some(name);
        }
        let place = (text.as_ptr() as usize, end);
        if let Some(signature) = self.pointed_results.borrow().get(&place) {
            return self.stated(signature, size);
        }
        if let Some(name) = text[start..end]
            .strip_prefix("(*")
            .and_then(|name| name.strip_suffix(')'))
            .filter(|name| name.chars().all(is_word))
        {
            if self.holds_another(above, name, size) {
                return Gives::Other;
            }
            let signature =
                (self.vars.get(name)).and_then(|var| self.function_pointed(&var.ty, ""));
            if let Some(signature) = signature {
                return self.stated(&signature, size);
            }
        }
        // `f(s)` without the address of `f`.
        if !text[start..end].starts_with('(') {
            return Gives::Unknown;
        }
        let shown = edited_line(line, edits);
        let start = call_start(&shown);
        let Some(callee) = callee_end(&shown, start).map(|end| &shown[start..end]) else {
            return Gives::Unknown;
        };
        // `(*table[2])` of a global that has a name.
        let named = !callee.contains("->") && global.is_some_and(|global| !callee.contains(global));
        if named || !unnamed(callee) {
            return Gives::Unknown;
        }
        Gives::Unnamed
    }

    /// [`Self::call_gives`] of the function at `address`; None where nothing
    /// says what it returns.
    fn function_gives(&self, address: u64, size: u64) -> Option<Gives> {
        if let Some(signature) = self.callee_signature(address)
            && let gives @ (Gives::Number | Gives::Other) = self.stated(&signature, size)
        {
            return Some(gives);
        }
        let number = self.runtime_number(address)?;
        Some(if number == size {
            Gives::Number
        } else {
            Gives::Other
        })
    }

    /// The bytes of the `float` or `double` the imported C function `name`
    /// returns by its documented declaration.
    fn imported_number(&self, name: &str) -> Option<u64> {
        use crate::decompile::protos::Family;
        let family = match self.abi.name {
            "win64" => Family::Windows,
            "sysv-x86_64" => Family::Posix,
            _ => return None,
        };
        declared_number(family, name)
    }

    /// Whether a line of `above` gives the variable `name` a function that is
    /// stated to return something else than a number of `size` bytes, or
    /// compares it with one: `if (v2 != f) (*v2)(s);` is how GCC writes a
    /// virtual call where it has the code of the function it expects in place
    /// of the call.
    fn holds_another(&self, above: &[SourceLine], name: &str, size: u64) -> bool {
        let forms = [
            format!("{name} = "),
            format!("({name} != "),
            format!("({name} == "),
        ];
        above
            .iter()
            .filter(|line| {
                line.text.contains(&forms[1])
                    || line.text.contains(&forms[2])
                    || (line.text.split_once(&forms[0]))
                        .is_some_and(|(before, _)| !before.ends_with(is_word))
            })
            .flat_map(|line| line.tokens.iter().map(move |token| (line, token)))
            .filter_map(|(line, token)| match token.entity {
                // Not what `v2 = f(s)` calls: another function's address.
                Some(EntityRef::Address { address }) => {
                    let after = token.start as usize + usize::from(token.len);
                    (!line.text[after..].starts_with('(')).then_some(address)
                }
                _ => None,
            })
            .any(|address| {
                // Also of a compiler's copy, whose parameters may differ.
                (self.set)
                    .get(store::SIGNATURE, &annotations::address_key(address))
                    .and_then(|entry| {
                        let value = store::unpack(&entry.value);
                        store::in_text::signature_from_json(self.set, &value).ok()
                    })
                    .is_some_and(|signature| self.stated(&signature, size) == Gives::Other)
            })
    }

    /// Where the readable view would write a call and the number read out of
    /// XMM0 after it as one, though the call is not known to return that
    /// number: marks the read ([`OTHER_RESULT`]) if the stored text has it as
    /// a number and the call returns something else, and gives the variables
    /// that are numbers only by the types of what reads them
    /// ([`Self::result_number`]).
    ///
    /// [`OTHER_RESULT`]: crate::decompile::guesses::OTHER_RESULT
    pub(super) fn keep_results_apart(
        &self,
        lines: &[SourceLine],
        edits: &mut [Vec<LineEdit>],
    ) -> Vec<String> {
        let mut refused = Vec::new();
        for at in 1..lines.len() {
            if self.float_calls.contains_key(&(at - 1)) {
                continue;
            }
            let text = lines[at].text.as_str();
            if let Some((_, size)) = read_from_xmm0(text) {
                if self.call_gives(&lines[..at], size, &edits[at - 1]) == Gives::Other {
                    let end = text.len();
                    let mark = crate::decompile::guesses::OTHER_RESULT.to_owned();
                    own::replace(&mut edits[at], text, end, end, mark, "return");
                }
            } else if let Some((place, size)) = self.number_from_xmm0(text)
                && let Some((_, name)) = place.rsplit_once(' ')
                && !matches!(
                    self.call_gives(&lines[..at], size, &edits[at - 1]),
                    Gives::Number | Gives::Unnamed
                )
            {
                refused.push(name.to_owned());
            }
        }
        refused
    }

    /// `float v2` and 4 of `uint128_t v2 = __result_xmm0();`, where the
    /// variable is shown as that number.
    fn number_from_xmm0(&self, text: &str) -> Option<(String, u64)> {
        let (place, read) = text.trim().split_once(" = ")?;
        let name = place.strip_prefix("uint128_t ")?;
        let own::Retyped {
            own: own::Own::Float(size),
            ..
        } = self.retyped.get(name)?
        else {
            return None;
        };
        let ty = if *size == 4 { "float" } else { "double" };
        (read.strip_suffix(';')? == own::XMM0).then(|| (format!("{ty} {name}"), *size))
    }

    /// Whether the statement `at..` of `line` is one call of a function
    /// declared to return a `float` or a `double` of `size` bytes.
    fn returns_scalar(&self, line: &SourceLine, code: &str, at: usize, size: u64) -> bool {
        let Some(semi) = code[at..].find(';').map(|semi| at + semi) else {
            return false;
        };
        let end = at + code[at..semi].trim_end().len();
        at < end
            && self.is_call(line, code, at, end)
            && line
                .tokens
                .iter()
                .find(|token| token.start as usize == at)
                .and_then(called)
                .and_then(|address| self.function_gives(address, size))
                == Some(Gives::Number)
    }

    /// The bytes of the `float` or `double` the C runtime's routine at
    /// `callee` returns, by its documented declaration: where its PDB has
    /// nothing of it but one public symbol, or, for a routine written in
    /// assembly, `void fmod(void)`. A function of the program would have a
    /// record of its own, or a decorated name.
    fn runtime_number(&self, callee: u64) -> Option<u64> {
        use crate::decompile::protos;
        if self.abi.name != "win64" {
            return None;
        }
        let key = annotations::address_key(callee);
        let value = match self.set.get(store::SIGNATURE, &key) {
            Some(entry) => {
                let value = store::unpack(&entry.value);
                let stated = store::in_text::signature_from_json(self.set, &value).ok()?;
                (value["source"] == store::DEBUG_INFO
                    && value["assembly"] == true
                    && stated.ret.is_none()
                    && stated.params.is_empty())
                .then_some(value)?
            }
            None => {
                let value = store::unpack(&self.set.get(store::PUBLIC, &key)?.value);
                (value["names"].as_u64() == Some(1)).then_some(value)?
            }
        };
        let name = value["name"].as_str()?;
        if value["linkage_name"]
            .as_str()
            .is_some_and(|linkage| linkage != name)
        {
            return None;
        }
        declared_number(protos::Family::Windows, name)
    }

    /// The edits of [`Self::plan_float_results`] on line `index`: the call
    /// gives the number, and the line that read it goes. Whether the line is
    /// such a call.
    pub(super) fn float_call(
        &self,
        line: &SourceLine,
        index: usize,
        edits: &mut Vec<LineEdit>,
    ) -> bool {
        if let Some((from, to, given)) = self.float_calls.get(&index) {
            own::replace(edits, &line.text, *from, *to, given.clone(), "return");
            return true;
        }
        if index > 0 && self.float_calls.contains_key(&(index - 1)) {
            edits.clear();
            own::replace(
                edits,
                &line.text,
                0,
                line.text.len(),
                String::new(),
                "return",
            );
        }
        false
    }

    /// `f(x); return _mm_cvtsd_f64((__m128d)__result_xmm0());` where `f` is
    /// declared to return that `double` is `return f(x);`.
    pub(super) fn float_tail(&self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        const BETWEEN: &str = "; return ";
        let text = line.text.as_str();
        let Some(read) = text
            .find("_mm_cvts")
            .filter(|&at| text[..at].ends_with(BETWEEN))
        else {
            return;
        };
        let Some((size, length)) = xmm0_number(&text[read..]) else {
            return;
        };
        let Some(code) = operand::code(text) else {
            return;
        };
        let at = code.len() - code.trim_start().len();
        let from = read - BETWEEN.len();
        let to = read + length;
        if text[to..].starts_with(';')
            && code[at..].find(';') == Some(from - at)
            && self.returns_scalar(line, &code, at, size)
            && own::replace(edits, text, from, to, String::new(), "return")
        {
            own::replace(edits, text, at, at, "return ".to_owned(), "return");
        }
    }

    /// The `void *` parameters the text declares pointers to one element
    /// and reaches others through as well, all at constant offsets: a
    /// structure, not an array of that element.
    pub(super) fn plan_byte_pointers(&mut self, function: &[SourceLine]) {
        let candidates: Vec<(String, String)> = self
            .stored_params
            .iter()
            .filter(|(name, _)| {
                self.vars.get(*name).is_some_and(|var| {
                    matches!(self.strip(&var.ty), Ty::Pointer { to, .. }
                        if matches!(self.strip(&to), Ty::Void))
                })
            })
            .filter_map(|(name, spelled)| {
                let element = spelled.strip_suffix('*')?.trim_end();
                // A pointer to bytes has them already.
                let wide = fields::spelling_bytes(element).is_some_and(|bytes| bytes > 1);
                (wide && !element.ends_with('*')).then(|| (name.clone(), element.to_owned()))
            })
            .collect();
        let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        for (name, element) in candidates {
            let (mut other, mut constant) = (false, true);
            for text in function.iter().map(|line| line.text.as_str()) {
                if text.starts_with("//") {
                    continue;
                }
                for (at, _) in text.match_indices(name.as_str()) {
                    let end = at + name.len();
                    let after = &text[end..];
                    if at > 0 && word(text.as_bytes()[at - 1])
                        || after.bytes().next().is_some_and(word)
                    {
                        continue;
                    }
                    let index = after
                        .strip_prefix('[')
                        .and_then(|rest| Some(&rest[..rest.find(']')?]))
                        .or_else(|| {
                            after
                                .strip_prefix(" + ")?
                                .split([' ', ')', ',', ';'])
                                .next()
                        });
                    constant &= index.is_none_or(|index| literal_value(index).is_some());
                    // `*(uint8_t*)(p + 5 ..`, `*(uint8_t*)((uint64_t)p + 5)`
                    let before = &text[..at];
                    let before = before.strip_suffix("(uint64_t)").unwrap_or(before);
                    other |= before
                        .strip_suffix("*)(")
                        .or_else(|| before.strip_suffix("*)"))
                        .and_then(|before| before.rsplit("*(").next())
                        .is_some_and(|read| read.trim_end() != element && !read.contains('('));
                }
            }
            if other && constant {
                self.byte_pointers.insert(name);
            }
        }
    }

    /// The edit that leaves out the variable [`Self::plan_void_results`]
    /// found unread on line `index` of the function.
    pub(super) fn void_call(&self, line: &SourceLine, index: usize, edits: &mut Vec<LineEdit>) {
        if let Some(&(from, to)) = self.void_calls.get(&index) {
            own::replace(edits, &line.text, from, to, String::new(), "return");
        }
    }

    /// `return (uint64_t)(uint32_t)(c ? RED : BLUE);` of a function that
    /// returns the enum: C gives the conditional the enum's value without
    /// the conversions, all of which hold an `int`'s values from 0 up.
    pub(super) fn enum_return(
        &self,
        line: &SourceLine,
        returned: Option<&EnumValues>,
        edits: &mut Vec<LineEdit>,
    ) {
        let (Some(values), Some(code)) = (returned, operand::code(&line.text)) else {
            return;
        };
        if !edits.iter().any(|edit| edit.kind == "enumerator") {
            return;
        }
        let Some(keyword) = return_keyword(&code) else {
            return;
        };
        let Some(semi) = code.trim_end().strip_suffix(';').map(str::len) else {
            return;
        };
        let from = semi.min(keyword + "return ".len());
        let (start, end) = own::uncast(&code, from, semi);
        if start == from {
            return;
        }
        let (literals, whole) = own::literals(&code, start, end);
        let named = whole
            && !literals.is_empty()
            && literals.iter().all(|&(from, to, _)| {
                literal_value(&code[from..to]).is_some_and(|value| value <= i32::MAX as u64)
                    && edits.iter().any(|edit| {
                        (edit.start, edit.end) == (from, to)
                            && values
                                .enumerators
                                .iter()
                                .any(|(name, _)| crate::ident::display(name) == edit.text)
                    })
            });
        if named {
            own::replace(edits, &line.text, from, start, String::new(), "enumerator");
            if end < semi {
                own::replace(edits, &line.text, end, semi, String::new(), "enumerator");
            }
        }
    }
}

/// The identifiers of `text`, notes included, with their places.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.split(move |c: char| !part(c))
        .filter(|word| word.starts_with(|c: char| !c.is_ascii_digit()))
        .map(move |word| (word.as_ptr() as usize - text.as_ptr() as usize, word))
}

/// The places in `line` where it names variables without a read of them, those
/// it declares (`uint64_t v3, v8;`) or the one it gives a value (`v3 = v4;`,
/// `uint64_t *v3 = v4;`), and the name of the latter where the value is
/// computed: what it takes of the variable itself (`v3 = v3 + 1;`) is for
/// nobody else.
fn given_names(line: &str) -> (Vec<usize>, Option<&str>) {
    let Some(code) = line.trim_end().strip_suffix(';') else {
        return (Vec::new(), None);
    };
    let plain = |text: &str| {
        let kind = |c: char| c.is_ascii_alphanumeric() || " _*:<>,".contains(c);
        let first = text.split_whitespace().next().unwrap_or_default();
        text.chars().all(kind)
            && first.starts_with(|c: char| c.is_ascii_alphabetic())
            && !matches!(first, "return" | "goto" | "else" | "case" | "do")
    };
    match code.split_once(" = ") {
        Some((target, value)) => {
            let Some((at, name)) = words(target).last() else {
                return (Vec::new(), None);
            };
            let before = &target[..at];
            if at + name.len() != target.len() || !before.trim().is_empty() && !plain(before) {
                return (Vec::new(), None);
            }
            (vec![at], pure_argument(value).then_some(name))
        }
        None if plain(code) => (words(code).map(|(at, _)| at).collect(), None),
        None => (Vec::new(), None),
    }
}

/// Whether no run of the whole function `lines` comes from line `index` to one
/// of `reads` before one of `writes`, as the order its lines run in says. False
/// where that order is not known.
fn unread_after(lines: &[SourceLine], index: usize, reads: &[usize], writes: &[usize]) -> bool {
    let texts: Vec<String> = lines.iter().map(|line| line.text.clone()).collect();
    let Some(header) = crate::decompile::guesses::declaration(&texts) else {
        return false;
    };
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let Some(order) = crate::types::places::Lines::read(&texts, header) else {
        return false;
    };
    let first = header + 1;
    let Some(from) = index.checked_sub(first) else {
        return false;
    };
    let next = order.next();
    let mut seen = vec![false; next.len()];
    let mut work = match next.get(from) {
        Some(after) => after.clone(),
        None => return false,
    };
    while let Some(at) = work.pop() {
        if std::mem::replace(&mut seen[at], true) {
            continue;
        }
        if reads.contains(&(first + at)) {
            return false;
        }
        // The call's own line gives the variable another value too, but may
        // do so only under a condition.
        if !writes.contains(&(first + at)) {
            work.extend(&next[at]);
        }
    }
    true
}

/// The size of the number and the length of
/// `_mm_cvtss_f32((__m128)__result_xmm0())` or
/// `_mm_cvtsd_f64((__m128d)__result_xmm0())` where `text` starts with it.
fn xmm0_number(text: &str) -> Option<(u64, usize)> {
    [
        ("_mm_cvtss_f32((__m128)__result_xmm0())", 4),
        ("_mm_cvtsd_f64((__m128d)__result_xmm0())", 8),
    ]
    .into_iter()
    .find(|(read, _)| text.starts_with(read))
    .map(|(read, size)| (size, read.len()))
}

/// What a call is known to return, where a `float` or `double` is read out of
/// XMM0 after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Gives {
    /// A number of that size: the call is the number.
    Number,
    /// Something else: C would convert it, or has no such conversion.
    Other,
    /// Nothing says it, of a callee the text names, or of a line that is no
    /// call.
    Unknown,
    /// Nothing says it, and the callee is an address without a name or a type:
    /// the readable view writes it as the number, marked as a guess.
    Unnamed,
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Where the value of the statement `text` starts: after `uint64_t v1 = `,
/// which goes where nothing reads the variable, else at its first word.
fn call_start(text: &str) -> usize {
    let indent = text.len() - text.trim_start().len();
    let given = text[indent..].split_once(" = ").filter(|(place, _)| {
        let name = place.rsplit(' ').next().unwrap_or_default();
        own::is_value(name) && !place.contains(['(', '*', '"'])
    });
    given.map_or(indent, |(place, _)| indent + place.len() + " = ".len())
}

/// Where the arguments open of the statement at `start` of `text` that is one
/// call: `f(`, or `(*v1)(`.
fn callee_end(text: &str, start: usize) -> Option<usize> {
    let callee = &text[start..];
    if callee.starts_with('(') {
        let (_, close) = (operand::enclosing(text, start + 1, start + 1).ok()?)
            .filter(|(open, _)| *open == start)?;
        let end = close + 1;
        return text[end..].starts_with('(').then_some(end);
    }
    let open = callee.find('(')?;
    (open > 0 && !callee[..open].contains([' ', '='])).then_some(start + open)
}

/// The bytes of the `float` or `double` the C function `name` returns by its
/// documented declaration.
fn declared_number(family: crate::decompile::protos::Family, name: &str) -> Option<u64> {
    use crate::decompile::protos::{self, FloatKind, TypeKind};
    let known = protos::lookup_exact(family, name)?;
    match known.return_type().resolved().kind() {
        TypeKind::Float(FloatKind::Float) => Some(4),
        TypeKind::Float(FloatKind::Double) => Some(8),
        _ => None,
    }
}

/// Whether the text gave `name` to what has none: `v1`, `g_180012340`, `rcx`.
fn made_up(name: &str) -> bool {
    let digits = |prefix, radix| {
        name.strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_digit(radix)))
    };
    let register = name.len() == 3
        && name.starts_with('r')
        && ["ax", "bx", "cx", "dx", "si", "di", "bp", "sp"].contains(&&name[1..]);
    digits("v", 10) || digits("g_", 16) || digits("r", 10) || register
}

/// Whether the shown callee `(*v1)` or `(*v1->field_18)` is an address the
/// text has no name for: no member but those it makes up for an offset or a
/// slot of a class's table, and no variable that has a name.
fn unnamed(callee: &str) -> bool {
    let callee = callee.replace("->_vptr.", "->__vftable.");
    // A parameter that has a name, `(*callback)(s)`.
    let whole = callee.trim_start_matches(['(', '*']).trim_end_matches(')');
    if whole.chars().all(is_word) && !made_up(whole) {
        return false;
    }
    ["->", "."].iter().all(|arrow| {
        callee.split(arrow).skip(1).all(|member| {
            let name = member.split(|c| !is_word(c)).next().unwrap_or_default();
            name == "__vftable"
                || name.starts_with("field_")
                || *arrow == "." && callee.contains(&format!("__vftable.{name}"))
        })
    })
}

/// `float v2` and 4 of `float v2 = _mm_cvtss_f32((__m128)__result_xmm0());`,
/// `v2` where the variable is declared elsewhere.
fn read_from_xmm0(text: &str) -> Option<(&str, u64)> {
    let (place, read) = text.trim_start().split_once(" = ")?;
    let (size, length) = xmm0_number(read)?;
    let name = place
        .strip_prefix(if size == 4 { "float " } else { "double " })
        .unwrap_or(place);
    (&read[length..] == ";" && own::is_value(name)).then_some((place, size))
}

#[cfg(test)]
#[path = "calls_tests.rs"]
mod tests;
