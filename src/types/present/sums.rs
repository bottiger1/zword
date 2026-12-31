//! Places the text reaches by a computed address: the element of an array
//! with an index the code scales itself (`*(uint32_t*)((uint64_t)p + 8 +
//! (i << 5))` is `p->entries[i].serial`), and the address of one.
//!
//! The address is read as a sum ([`linear`]) and the sum as a path through
//! the type of the one typed pointer in it ([`layout::scaled_member_at`]):
//! every term of the sum is the index of an array on the path, so the path
//! has the address of the sum whatever the terms hold. What is not read
//! whole stays as it was, and the place is shown as any other is
//! ([`Context::exact`]).

use super::*;
use crate::types::{
    layout::{ScaledStep, Touched},
    linear::{self, Sum, Term},
    ranges::Bounds,
};
use own::Move;

/// The converted integer `(uint64_t)x` with the conversion and the
/// parentheses around it left out.
fn bare(code: &str, mut from: usize, mut to: usize, casts: &[&str]) -> (usize, usize) {
    loop {
        to = from + code[from..to].trim_end().len();
        from = to - code[from..to].trim_start().len();
        if !operand::operators(code, from, to).is_empty() {
            return (from, to);
        }
        if let Some(cast) = casts.iter().find(|cast| code[from..to].starts_with(**cast)) {
            from += cast.len();
        } else if code[from..to].starts_with('(')
            && matches!(
                operand::enclosing(code, from + 1, from + 1),
                Ok(Some((open, close))) if open == from && close + 1 == to
            )
        {
            from += 1;
            to -= 1;
        } else {
            return (from, to);
        }
    }
}

/// `text` with the edits inside `from..to` made; None where one is not
/// whole inside.
fn shown(text: &str, (from, to): (usize, usize), edits: &[LineEdit]) -> Option<String> {
    let mut out = String::new();
    let mut at = from;
    for edit in edits {
        if edit.end < from || edit.start > to || edit.end == from && edit.start < from {
            continue;
        }
        // An insertion at either end may belong to what stands beside.
        if edit.start == edit.end && (edit.start == from || edit.start == to) {
            return None;
        }
        if edit.start == to || edit.end == from {
            continue;
        }
        if edit.start < at || edit.end > to {
            return None;
        }
        out.push_str(&text[at..edit.start]);
        out.push_str(&edit.text);
        at = edit.end;
    }
    out.push_str(&text[at..to]);
    Some(out)
}

/// Whether the place `start..end` is only set to 0 or copied from or to
/// another place in memory.
fn moved(code: &str, start: usize, end: usize) -> bool {
    let memory = |text: &str| text.starts_with('*') || text.contains("->") || text.contains('[');
    let after = code[end..].trim_start();
    if let Some(value) = after
        .strip_prefix("= ")
        .and_then(|rest| rest.strip_suffix(';'))
    {
        let (from, to) = bare(value, 0, value.len(), &["(uint32_t)", "(uint64_t)"]);
        let value = &value[from..to];
        return matches!(value, "0" | "0.0" | "0.0f")
            || memory(value) && operand::operators(value, 0, value.len()).is_empty();
    }
    after.starts_with(';')
        && code[..start]
            .strip_suffix(" = ")
            .is_some_and(|place| memory(place.trim_start()))
}

/// `size` bytes at the address itself, read or written as `read`. Moved as
/// an integer, bytes may still be a floating-point number.
fn touched(size: u64, read: Read, moved: bool) -> Touched {
    Touched {
        delta: 0,
        size,
        float: !moved && read == Read::Float,
        moved,
    }
}

/// One term of a sum as the page shows it.
#[derive(Debug, Clone)]
pub(super) struct Part {
    scale: i64,
    /// The stored text has 64 bits there.
    wide: bool,
    /// The term without its conversion to 64 bits, as stored.
    name: String,
    /// The typed place it is.
    place: Option<(String, Ty)>,
    /// How it is shown as a whole subscript, which converts it alike.
    alone: Option<String>,
    /// How it is shown among others, with 64 bits.
    text: Option<String>,
}

/// A sum a variable holds ([`Context::plan_sums`]).
#[derive(Debug, Clone)]
pub(super) struct Held {
    offset: i64,
    parts: Vec<Part>,
}

impl Held {
    fn add(&mut self, part: Part) -> Option<()> {
        match self
            .parts
            .iter_mut()
            .find(|known| known.wide == part.wide && known.name == part.name)
        {
            Some(known) => known.scale = known.scale.checked_add(part.scale)?,
            None => self.parts.push(part),
        }
        (self.parts.len() <= 8).then_some(())
    }
}

/// The index `at` and each of `terms` that many times, as one integer of 64
/// bits.
fn index_text(parts: &[Part], at: i64, terms: &[(usize, i64)]) -> Option<String> {
    if terms.is_empty() {
        return Some(at.to_string());
    }
    if let (0, &[(term, 1)]) = (at, terms) {
        return parts[term].alone.clone();
    }
    let mut out = String::new();
    for &(term, times) in terms {
        if !out.is_empty() {
            out.push_str(" + ");
        }
        out.push_str(parts[term].text.as_ref()?);
        if times != 1 {
            out.push_str(&format!(" * {times}"));
        }
    }
    match at {
        0 => {}
        at if at < 0 => out.push_str(&format!(" - {}", at.unsigned_abs())),
        at => out.push_str(&format!(" + {at}")),
    }
    Some(out)
}

/// `text` as an integer: `(uint64_t)k` for `((uint8_t *)k)`, the cast that
/// makes a pointer of a parameter the code adds to.
fn integer_of(text: String) -> String {
    let mut inside = text.trim();
    while let Some(within) = inside
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        && within.starts_with('(')
    {
        inside = within;
    }
    let pointed = inside
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(" *)"))
        .filter(|(to, name)| is_identifier(to) && is_identifier(name));
    match pointed {
        Some((_, name)) => format!("(uint64_t){name}"),
        None => text,
    }
}

/// Whether nothing at `others` changes the variable or takes its address.
fn settled(codes: &[String], others: &[(usize, usize, usize)]) -> bool {
    others.iter().all(|&(line, start, end)| {
        let code = &codes[line];
        !code[..start].ends_with('&') | code[..start].ends_with("&&")
            // `*(T*)v = x;` stores where it points to.
            && (!code[end..].trim_start().starts_with("= ") || code[..start].ends_with(['*', ')']))
            && pointer_use(code, start, end) != Some(PointerUse::Updated)
    })
}

/// Whether no line gives the parameter `name` a value or takes its address.
fn never_given(codes: &[String], name: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    codes.iter().enumerate().all(|(line, code)| {
        code.match_indices(name).all(|(start, _)| {
            let end = start + name.len();
            code[..start].ends_with(word)
                || code[end..].starts_with(word)
                || settled(codes, &[(line, start, end)])
        })
    })
}

/// Whether every value `term` is computed from is the same at `line`, where
/// `held` is given it, and at each use of `held`, also in a loop. That line
/// does nothing else, under no condition, and all uses come after it in its
/// block, wherever `held` is declared. With no label before the last use,
/// every way to a use comes from there and passes only the lines up to that
/// use, or to the end of a block opened before it. What is computed
/// from `held` may be used later: that variable is asked for `term` too.
fn stands_to_the_last_use(
    codes: &[String],
    uses: &BTreeMap<String, own::Uses>,
    (line, held): (usize, &own::Uses),
    term: &str,
) -> bool {
    // Not `if (n != 0) v2 = v1 * 40;`: the value may be from another round.
    let alone = |step: &Move| codes[line][..step.place.0].trim().is_empty();
    if held.declared != 1
        || !matches!(held.moves.as_slice(), [(_, step)] if step.declares || alone(step))
        || held.others.iter().any(|&(at, ..)| at <= line)
    {
        return false;
    }
    let Some(last) = held.others.iter().map(|(line, ..)| *line).max() else {
        return false;
    };
    let mut end = line;
    let mut depth = 0i32;
    for (index, code) in codes.iter().enumerate().skip(line + 1) {
        if index > last && depth == 0 {
            break;
        }
        for byte in code.bytes() {
            depth += i32::from(byte == b'{') - i32::from(byte == b'}');
            if depth < 0 {
                return false;
            }
        }
        // A `case` of a `switch` before it, or what a `goto` names.
        if code.trim_end().ends_with(':') {
            return false;
        }
        end = index;
    }
    if last <= line || end < last || depth != 0 {
        return false;
    }
    // Numbers, conversions and variables alone: what is loaded may change.
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let plain = term.chars().all(|c| word(c) || " ()+-*&|^<>~".contains(c));
    let calls = term
        .match_indices('(')
        .any(|(at, _)| term[..at].ends_with(word));
    let loads = term.contains("*)") || term.contains("*(") || term.starts_with(['*', '&']);
    if !plain || calls || loads || term.contains("--") || term.contains("++") {
        return false;
    }
    let mut named = 0;
    let stand = term
        .split(|c| !word(c))
        .filter(|name| !name.is_empty())
        .all(|name| {
            if name.starts_with(|c: char| c.is_ascii_digit())
                || matches!(name, "uint32_t" | "int32_t" | "uint64_t" | "int64_t")
            {
                return true;
            }
            named += 1;
            // A variable the text declares, whose address nothing has: all
            // else is memory, which a call or a store may change.
            own::is_value(name)
                && uses.get(name).is_some_and(|uses| {
                    uses.declared > 0
                        && settled(codes, &uses.others)
                        && (uses.moves.iter()).all(|(at, _)| *at < line || *at > end)
                })
        });
    stand && named > 0
}

impl linear::Names for Context<'_> {
    fn integer(&self, name: &str) -> Option<u64> {
        match self.decls.get(name) {
            Some(decl) => decl.integer,
            None => (self.global_names.contains_key(name)
                && self.spellings.get(name).map(String::as_str) == Some("uint64_t"))
            .then_some(8),
        }
    }

    fn step(&self, name: &str) -> Option<u64> {
        match self.decls.get(name)?.declared.as_ref()? {
            fields::Declared::Pointer { bytes, .. } => Some(*bytes),
            _ => None,
        }
    }

    fn element(&self, name: &str) -> Option<u64> {
        match self.decls.get(name)?.declared.as_ref()? {
            fields::Declared::Pointer { element, .. } => operand::integer(element),
            _ => None,
        }
    }

    fn field(&self, name: &str, field: &str) -> Option<u64> {
        match self.inferred(name, field)? {
            (bytes, Read::Integer { .. }) => Some(bytes),
            _ => None,
        }
    }
}

/// Whether the value at `start..end` is an argument of a call or what is
/// returned, as it is.
fn handed(code: &str, start: usize, end: usize) -> bool {
    let mut before = code[..start].trim_end();
    if let Some(open) = before.strip_suffix("(uint64_t)") {
        before = open.trim_end();
    }
    let called = before.strip_suffix('(').is_some_and(|callee| {
        callee
            .bytes()
            .last()
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b')'))
    });
    (called || before.ends_with(',') || before.ends_with("return"))
        && code[end..].trim_start().starts_with([')', ',', ';'])
}

/// How many elements before the start of an array the address its index is
/// added to is looked for: `names[kind - 1000]`.
const NEAR_ELEMENTS: u64 = 1024;

/// The same for data that only may have an array in it.
const NEAR_UNKNOWN: u64 = 64;

/// Whether these are the ends of an integer type.
fn whole_width((low, high): (i64, i64)) -> bool {
    let unsigned = low == 0 && [8, 16, 32].iter().any(|bits| high == (1 << bits) - 1);
    unsigned
        || [7, 15, 31]
            .iter()
            .any(|bits| low == -(1 << bits) && high == (1 << bits) - 1)
}

/// Where anything with a name starts, whether or not its type is known.
pub(super) fn global_starts(set: &AnnotationSet) -> Arc<BTreeSet<u64>> {
    set.memo("types.global_starts", || {
        [store::GLOBAL, store::PUBLIC]
            .into_iter()
            .flat_map(|kind| set.kind(kind))
            .filter_map(|(key, _)| annotations::parse_address_key(key))
            .collect()
    })
}

impl Context<'_> {
    /// [`layout::scaled_member_at`]; for an address, the first element of an
    /// array rather than the array.
    pub(super) fn scaled_member(
        &self,
        pointee: &Ty,
        offset: i64,
        scales: &[i64],
        size: Option<u64>,
        touched: &[Touched],
        bounds: &[Bounds],
    ) -> Option<(Vec<ScaledStep>, Ty)> {
        let found = layout::scaled_member_at(
            pointee,
            offset,
            scales,
            size,
            touched,
            bounds,
            &self.abi,
            &self.resolvers,
        );
        // A class of nothing but its table is as large as that.
        if scales.is_empty()
            && let Some(size) = size
            && found
                .as_ref()
                .is_none_or(|(_, ty)| self.aggregate(ty).is_some())
            && let Some(def) = self.aggregate(pointee)
            && let Ok(offset) = u64::try_from(offset)
            && let Some((path, ty)) = self.table_member(&def, offset, size)
        {
            let step = |step| match step {
                layout::PathStep::Field(name) => ScaledStep::Field(name),
                layout::PathStep::Index(at) => ScaledStep::Index {
                    at: at.cast_signed(),
                    terms: Vec::new(),
                },
            };
            return Some((path.into_iter().map(step).collect(), ty));
        }
        let (mut path, mut ty) = found?;
        while size.is_none()
            && let Ty::Array { of, .. } = self.strip(&ty)
        {
            path.push(ScaledStep::Index {
                at: 0,
                terms: Vec::new(),
            });
            ty = *of;
        }
        Some((self.without_bases_from(pointee, path), ty))
    }

    /// Whether the elements the first step of `path` goes over are several of
    /// the class `pointee` each, and its constant is no whole number of them
    /// (`p[i * 4 + 2]`, `p[n + 2]` with `n = i * 4`): the pointer is of a base class, or of the first
    /// member, of what the array holds, and the names of `pointee` say
    /// nothing of the bytes behind the first of each.
    pub(super) fn other_stride(
        &self,
        pointee: &Ty,
        path: &[ScaledStep],
        bounds: &[Bounds],
    ) -> bool {
        let Some(ScaledStep::Index { at, terms }) = path.first() else {
            return false;
        };
        *at != 0
            && !terms.is_empty()
            && self.aggregate(pointee).is_some()
            && terms.iter().all(|&(term, times)| {
                let of = bounds.get(term).and_then(|bounds| bounds.multiple);
                at % times.saturating_mul(of.unwrap_or(1)).max(1) != 0
            })
    }

    /// The global whose address a term is: the object the sum's path starts
    /// in, the type there, the bytes into it, whether the object is an array
    /// of the type, and how many bytes of it are left.
    fn global_part(&self, part: &Part) -> Option<(String, Ty, i64, bool, i64)> {
        if part.scale != 1 || !part.wide {
            return None;
        }
        let hex = part.name.strip_prefix("&g_")?;
        let address = u64::from_str_radix(hex, 16).ok()?;
        let (name, ty, into, array) = self.global_object(address)?;
        let (_, global) = self.enclosing(address)?;
        let left = i64::try_from(global.size).ok()?.checked_sub(into)?;
        Some((name, ty, into, array, left))
    }

    /// Where the one global array starts that `address` can be of, when the
    /// code adds an index of `scale` bytes a step to it that it does not
    /// bound. The address of `b[i - k]` is `k` elements before `b`, wherever
    /// that is, and that of `b[i]` with `i` counted up to 0 is the end of
    /// `b`. So an address before an array names none, whatever is there; and
    /// one in the first element of an array names that array only where
    /// nothing right before it and nothing behind it, of any type, can have
    /// such elements ([`Context::may_index`]).
    fn only_array(&self, address: u64, scale: i64, size: u64, touched: &[Touched]) -> Option<u64> {
        let stride = u64::try_from(scale).ok()?;
        if stride < 2 || size > stride {
            return None;
        }
        let (start, global) = self.enclosing(address)?;
        let Ty::Array { of, .. } = self.strip(&global.ty) else {
            return None;
        };
        if address - start >= stride
            || global.size != global.whole
            || self.size_of(&of) != Some(stride)
        {
            return None;
        }
        let elements = (address, stride, size, touched);
        let starts = global_starts(self.set);
        // What `b[n + i]` with `i` below 0 is of.
        if let Some(&before) = starts.range(..start).next_back()
            && self.may_index(before, start, elements)
        {
            return None;
        }
        let near = address.checked_add(stride.checked_mul(NEAR_ELEMENTS)?)?;
        // A long array may reach further.
        let behind = start.checked_add(global.size)?.min(near);
        let mut others = starts.range(behind..near).copied().peekable();
        while let Some(from) = others.next() {
            let to = others.peek().copied().unwrap_or(near);
            if self.may_index(from, to, elements) {
                return None;
            }
        }
        Some(start)
    }

    /// Whether the object at `from`, before the next one at `to`, may have an
    /// array an index of `stride` bytes a step is of that reads `size` bytes
    /// at `address`. The kind of number read says nothing: compilers move a
    /// `float` as an integer.
    fn may_index(
        &self,
        from: u64,
        to: u64,
        (address, stride, size, touched): (u64, u64, u64, &[Touched]),
    ) -> bool {
        let far = from.saturating_sub(address) > stride * NEAR_UNKNOWN;
        let Some(other) = self.globals.get(&from) else {
            // Without a type.
            return !far;
        };
        // What has no name behind it is of code without debug information, or
        // a string or a table of a `switch`; less than 16 bytes before a
        // multiple of 16 are padding.
        let unnamed = to.saturating_sub(from.saturating_add(other.size));
        if unnamed >= stride && !(to.is_multiple_of(16) && unnamed < 16) && !far {
            // The debug information has every array this function's source sees.
            let recorded = (self.set)
                .get(store::SIGNATURE, &annotations::address_key(self.entry))
                .is_some_and(|entry| store::unpack(&entry.value)["source"] == store::DEBUG_INFO);
            if !recorded {
                return true;
            }
        }
        if let Ty::Array { of, .. } = self.strip(&other.ty)
            && self.size_of(&of) == Some(stride)
        {
            // Whether an element has something of that size there.
            let into = (i128::from(address) - i128::from(from)).rem_euclid(i128::from(stride));
            let any: Vec<Touched> = touched
                .iter()
                .map(|touched| Touched {
                    float: false,
                    moved: true,
                    ..*touched
                })
                .collect();
            let (Ok(into), Ok(scale)) = (i64::try_from(into), i64::try_from(stride)) else {
                return true;
            };
            let place = (into, scale, size);
            return layout::has_scaled_member(&of, place, &any, &self.abi, &self.resolvers);
        }
        self.has_array(&other.ty, (stride, size), &mut 0)
    }

    /// Whether `ty` has an array in it an index of `stride` bytes a step may
    /// be of, where `size` bytes are read.
    fn has_array(&self, ty: &Ty, (stride, size): (u64, u64), steps: &mut u32) -> bool {
        *steps += 1;
        if *steps > 256 {
            return true;
        }
        match self.strip(ty) {
            Ty::Array { of, .. } => {
                let element = self.size_of(&of);
                let steps_over =
                    element.is_none_or(|element| element != 0 && stride.is_multiple_of(element));
                // Several elements may be moved at once.
                let read = self.aggregate(&of).is_some()
                    || element.is_none_or(|element| element != 0 && size.is_multiple_of(element));
                steps_over && read || self.has_array(&of, (stride, size), steps)
            }
            ty @ Ty::Named {
                kind: DefKind::Struct | DefKind::Union,
                ..
            } => self.aggregate(&ty).is_none_or(|def| {
                !def.all_members()
                    || (def.fields.iter())
                        .any(|field| self.has_array(&field.ty, (stride, size), steps))
            }),
            _ => false,
        }
    }

    /// The least and the greatest value of a term, where the text proves
    /// them ([`ranges::Ranges::limits`](crate::types::ranges::Ranges)).
    fn limits(&self, text: &str, at: usize, part: &Part) -> Option<(i64, i64)> {
        let bytes = |name: &str| linear::Names::integer(self, name);
        (self.ranges).limits((text, self.source), at, &part.name, &bytes)
    }

    /// The pointer a term is, as it is shown, and what it points to.
    fn pointer_part(&mut self, part: &Part) -> Option<(String, Ty)> {
        if part.scale != 1 || !part.wide {
            return None;
        }
        let name = part.name.as_str();
        let (text, ty) = if self.vars.contains_key(name) {
            let ty = self.vars.get(name)?.ty.clone();
            (self.typed_base(name, Some(&ty)), ty)
        } else if let Some(global) = self.pointer_global(name) {
            global
        } else if let Some(global) = name
            .strip_prefix("*(uint64_t*)&")
            .and_then(|name| self.global_names.get(name))
            .and_then(|address| self.global_pointer(*address))
        {
            global
        } else {
            let (text, ty) = part.place.clone()?;
            // A frame slot or a global by its name: the text declares it as
            // an integer.
            if is_identifier(&text) {
                let pointer = match self.strip(&ty) {
                    Ty::Pointer { to, size, .. } => Ty::Pointer {
                        to,
                        size,
                        reference: false,
                    },
                    _ => return None,
                };
                (format!("(({}){text})", c::render(&pointer, "")), pointer)
            } else {
                (text, ty)
            }
        };
        let Ty::Pointer { to, .. } = self.strip(&ty) else {
            return None;
        };
        let text = if text.starts_with('*') || text.contains(' ') && !text.starts_with("((") {
            format!("({text})")
        } else {
            text
        };
        Some((text, *to))
    }

    /// The terms of a sum the line has, with the edits so far made; what a
    /// variable holds ([`Context::plan_sums`]) in its place. None where the
    /// sum is too long.
    fn parts(&self, (text, code): (&str, &str), sum: &Sum, edits: &[LineEdit]) -> Option<Held> {
        let mut out = Held {
            offset: sum.offset,
            parts: Vec::new(),
        };
        for term in &sum.terms {
            let (from, to) = bare(code, term.start, term.end, &["(uint64_t)"]);
            // `((uint8_t *)k)[..]`: bytes from a pointer are the number.
            let (at, end) = bare(code, from, to, &["(uint64_t)", "(uint8_t *)"]);
            let pointer = (at, end) != (from, to) && is_identifier(&code[at..end]);
            let (from, to) = if pointer { (at, end) } else { (from, to) };
            let name = &code[from..to];
            // An index is an integer.
            let number = pointer
                .then(|| shown(text, (from, to), edits))
                .flatten()
                .map(integer_of)
                .map(|text| {
                    if text.starts_with('(') {
                        return text;
                    }
                    let integer = self
                        .vars
                        .get(name)
                        .is_some_and(|var| matches!(self.strip(&var.ty), Ty::Base { .. }));
                    if integer {
                        text
                    } else {
                        format!("(uint64_t){text}")
                    }
                });
            if term.wide
                && self.sums_through(name)
                && let Some(held) = self.held.get(name)
            {
                let by = held.offset.checked_mul(term.scale)?;
                out.offset = out.offset.checked_add(by)?;
                for part in &held.parts {
                    let mut part = part.clone();
                    part.scale = part.scale.checked_mul(term.scale)?;
                    out.add(part)?;
                }
                continue;
            }
            let place = self
                .places
                .borrow()
                .iter()
                .find(|place| {
                    (place.start, place.end) == (from, to)
                        && place.bytes == 8
                        && !place.member.starts_with('&')
                })
                .map(|place| (place.member.clone(), place.ty.clone()));
            // `(int32_t)p->n` of an `int` member.
            let (within, end) = bare(code, from, to, &["(int32_t)"]);
            let int = self
                .places
                .borrow()
                .iter()
                .find(|place| {
                    (place.start, place.end) == (within, end)
                        && place.bytes == 4
                        && matches!(
                            self.strip(&place.ty),
                            Ty::Base {
                                encoding: Encoding::Signed,
                                size: 4,
                                ..
                            }
                        )
                        && code[from..within].contains("(int32_t)")
                })
                .map(|place| place.member.clone());
            let alone = match int {
                Some(member) => Some(member),
                None if number.is_some() => number.clone(),
                None => shown(text, (from, to), edits).map(integer_of),
            };
            out.add(Part {
                scale: term.scale,
                wide: term.wide,
                name: name.to_owned(),
                place,
                alone,
                text: if number.is_some() {
                    number
                } else {
                    shown(text, (term.start, term.end), edits).map(|text| {
                        let text = integer_of(text);
                        let text = text.trim();
                        let text = if operand::operators(code, term.start, term.end).is_empty() {
                            text.to_owned()
                        } else {
                            format!("({text})")
                        };
                        if term.wide {
                            text
                        } else {
                            format!("(uint64_t){text}")
                        }
                    })
                },
            })?;
        }
        out.parts.retain(|part| part.scale != 0);
        Some(out)
    }

    /// What is known of the value `part` is, at `at` of the line.
    fn bounds(&self, text: &str, at: usize, part: &Part) -> Bounds {
        self.ranges.bounds((text, self.source), at, &part.name)
    }

    /// The first byte the sum of `offset` and `parts` can be the address of,
    /// and the one behind the last of the `size` there.
    fn span(
        &self,
        text: &str,
        at: usize,
        (offset, size): (i64, Option<u64>),
        parts: &[Part],
    ) -> Option<(i64, i64)> {
        let (mut least, mut most) = (offset, offset);
        for part in parts {
            let (low, high) = self.limits(text, at, part)?;
            let ends = (low.checked_mul(part.scale)?, high.checked_mul(part.scale)?);
            least = least.checked_add(ends.0.min(ends.1))?;
            most = most.checked_add(ends.0.max(ends.1))?;
        }
        let last = most.checked_add(i64::try_from(size.unwrap_or(1)).ok()?)?;
        Some((least, last))
    }

    /// Whether that is in an object which `reach` has the bytes before and
    /// behind of.
    fn stays(
        &self,
        text: &str,
        at: usize,
        what: (i64, Option<u64>),
        parts: &[Part],
        reach: Option<(i64, i64)>,
    ) -> bool {
        reach.is_some_and(|(into, left)| {
            self.span(text, at, what, parts)
                .is_some_and(|(least, last)| least >= -into && last <= left)
        })
    }

    /// The place `sum` is the address of, and its type: of `size` bytes, or
    /// the outermost one there.
    /// With `open`, what is done with the address is not all known: without a
    /// constant it may be the common part of the addresses of several arrays,
    /// and names none.
    fn place_of(
        &mut self,
        lines: (&str, &str),
        sum: &Sum,
        size: Option<u64>,
        (touched, open): (&[Touched], bool),
        edits: &[LineEdit],
    ) -> Option<(String, Ty)> {
        let Held { offset, mut parts } = self.parts(lines, sum, edits)?;
        let mut base = None;
        let mut object = None;
        let mut reach = None;
        for (index, part) in parts.iter().enumerate() {
            let pointer = match self.global_part(part) {
                Some((name, ty, into, array, left)) => {
                    object = Some((into, array));
                    reach = Some((into, left));
                    Some((name, ty))
                }
                None => self.pointer_part(part),
            };
            if let Some(pointer) = pointer
                && base.replace((index, pointer)).is_some()
            {
                return None;
            }
        }
        // A number in no object with a type may be that of an array behind it.
        let base = base.or_else(|| {
            let number = |part: &Part| part.scale == 1 && part.wide && part.name.starts_with("&g_");
            let index = parts.iter().position(number)?;
            Some((index, (String::new(), Ty::Void)))
        });
        let (base, (mut name, mut pointee)) = base?;
        let number = parts.remove(base);
        let at_number =
            (number.name.strip_prefix("&g_")).and_then(|hex| u64::from_str_radix(hex, 16).ok());
        let at = sum.terms.first()?.start;
        // The number in an indexed address is that of `a[i - 3]` as well as
        // of `b[i]`: the object is only known where every index the code can
        // have here stays in it, or where nothing else there is an array
        // the number could be meant for.
        if let Some(address) = at_number
            && !self.stays(lines.0, at, (offset, size), &parts, reach)
        {
            let limits = parts.iter().map(|part| self.limits(lines.0, at, part));
            let limits: Vec<Option<(i64, i64)>> = limits.collect();
            let (into, array);
            (name, pointee, into, array) = match (limits.as_slice(), parts.as_slice()) {
                // All an integer of that width can be: the code says nothing.
                ([limit], [index]) if limit.is_none_or(whole_width) => {
                    let first = address.checked_add_signed(offset)?;
                    let start = self.only_array(first, index.scale, size?, touched)?;
                    let into = i128::from(address) - i128::from(start);
                    let (name, ty, _, array) = self.global_object(start)?;
                    (name, ty, i64::try_from(into).ok()?, array)
                }
                // They may all stay in the object the number was folded from.
                _ => {
                    reach?;
                    let (least, last) = self.span(lines.0, at, (offset, size), &parts)?;
                    let first = address.checked_add_signed(least)?;
                    let (name, ty, into, array) = self.global_object(first)?;
                    let (_, global) = self.enclosing(first)?;
                    if into.checked_add(last - least)? > i64::try_from(global.size).ok()? {
                        return None;
                    }
                    (name, ty, into.checked_sub(least)?, array)
                }
            };
            object = Some((into, array));
        }
        let offset = offset.checked_add(object.map_or(0, |(into, _)| into))?;
        let scales: Vec<i64> = parts.iter().map(|part| part.scale).collect();
        let bounds: Vec<Bounds> = parts
            .iter()
            .map(|part| self.bounds(lines.0, at, part))
            .collect();
        let (path, ty) = self.scaled_member(&pointee, offset, &scales, size, touched, &bounds)?;
        if object.is_none() && path.len() > 1 && self.other_stride(&pointee, &path, &bounds) {
            return None;
        }
        if open && offset == 0 && path.len() > 1 {
            return None;
        }
        // What shares a `_Bool`'s byte is only known at a constant offset.
        if self.is_bool(&ty) {
            return None;
        }
        let mut out = name;
        let mut arrow = false;
        for (index, step) in path.iter().enumerate() {
            match step {
                // The global is the object itself, or the array of them.
                ScaledStep::Index { at, terms } if index == 0 && object.is_some() => {
                    if object.is_some_and(|(_, array)| array) {
                        let index = index_text(&parts, *at, terms)?;
                        out.push_str(&format!("[{index}]"));
                    } else if *at != 0 || !terms.is_empty() {
                        return None;
                    }
                }
                ScaledStep::Index { at: 0, terms } if index == 0 && terms.is_empty() => {
                    arrow = true;
                    if path.len() == 1 {
                        out.insert(0, '*');
                    }
                }
                ScaledStep::Index { at, terms } => {
                    // An array the pointer itself points to.
                    if std::mem::take(&mut arrow) {
                        out.push_str("[0]");
                    }
                    let index = index_text(&parts, *at, terms)?;
                    out.push_str(&format!("[{index}]"));
                }
                ScaledStep::Field(field) => {
                    out.push_str(if std::mem::take(&mut arrow) {
                        "->"
                    } else {
                        "."
                    });
                    out.push_str(&crate::ident::display(field));
                }
            }
        }
        self.note_type(&pointee);
        Some((out, ty))
    }

    /// Notes the variables that hold a sum of values nothing changes while
    /// they do: `v1 = (uint64_t)t + i * 0x28`, given once, where `t` and
    /// `i` are parameters nothing is assigned to, or variables given once,
    /// before. A place reached through one is reached through the sum.
    pub(super) fn plan_sums(&mut self, function: &[SourceLine]) {
        if self.abi.pointer_size != 8 || self.vars.is_empty() && self.globals.is_empty() {
            return;
        }
        let Some((codes, uses)) = own::uses(function, &[]) else {
            return;
        };
        // Run again, a line gives a variable another value. The block of
        // `do { ... } while (0);` runs once.
        let once = |code: &str| code == "} while (0);";
        let blocks =
            |start: &dyn Fn(&str) -> bool| codes.iter().filter(|code| start(code.trim())).count();
        let single = blocks(&|code| code == "do {") == blocks(&once);
        let repeats = codes.iter().any(|code| {
            let code = code.trim();
            !(single && (code == "do {" || once(code)))
                && (looped(code) || code.contains("goto ") || code.contains("} while"))
        });
        let mut given: Vec<(usize, &String, Move)> = uses
            .iter()
            .filter(|(name, uses)| {
                uses.declared == 1 && uses.moves.len() == 1 && self.sums_through(name)
            })
            .filter(|(_, uses)| settled(&codes, &uses.others))
            .map(|(name, uses)| (uses.moves[0].0, name, uses.moves[0].1))
            .collect();
        given.sort_by_key(|(line, ..)| *line);
        self.touched = given
            .iter()
            .map(|(_, name, _)| ((*name).clone(), self.touched_through(name, &codes)))
            .collect();
        let mut kept: HashMap<String, bool> = HashMap::new();
        // What a sum held is read with in place of the variable: a sum of
        // that variable is read with the same.
        let mut read_with: HashMap<String, Vec<String>> = HashMap::new();
        for (line, name, step) in given {
            let code = codes[line].as_str();
            let (mut from, mut to) = step.value;
            // `(struct s_1 *)(<sum>)`.
            (from, to) = bare(code, from, to, &[]);
            if let Some(decl) = self
                .decls
                .get(name)
                .and_then(|decl| decl.declared.as_ref())
                .map(|declared| format!("({})", declared.spelled()))
                && code[from..to].starts_with(&decl)
                && operand::operators(code, from, to).is_empty()
            {
                (from, to) = bare(code, from + decl.len(), to, &[]);
            }
            if operand::operators(code, from, to).is_empty() {
                continue;
            }
            let Some(sum) = linear::sum(code, from, to, self) else {
                continue;
            };
            let mut with: Vec<String> = Vec::new();
            // Names alone: what is loaded may change.
            let stands = sum.terms.iter().all(|term| {
                let (from, to) = bare(
                    code,
                    term.start,
                    term.end,
                    &["(uint64_t)", "(int64_t)", "(uint32_t)", "(int32_t)"],
                );
                let term = &code[from..to];
                let to_the_last_use = |term: &str| {
                    uses.get(name).is_some_and(|held| {
                        stands_to_the_last_use(&codes, &uses, (line, held), term)
                    })
                };
                let through: Vec<&String> = term
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .filter_map(|name| read_with.get(name))
                    .flatten()
                    .collect();
                if !through.iter().all(|term| to_the_last_use(term)) {
                    return false;
                }
                with.extend(through.into_iter().cloned());
                if to_the_last_use(term) {
                    with.push(term.to_owned());
                    return true;
                }
                if own::is_value(term) {
                    return uses.get(term).is_some_and(|uses| {
                        !repeats
                            && uses.declared == 1
                            && uses.moves.len() == 1
                            && uses.moves[0].0 < line
                            && settled(&codes, &uses.others)
                    });
                }
                *kept.entry(term.to_owned()).or_insert_with(|| {
                    is_identifier(term)
                        && self.decls.contains_key(term)
                        && !term.starts_with("local_")
                        && !term.starts_with("home_")
                        && never_given(&codes, term)
                })
            });
            if !stands {
                continue;
            }
            let held = self.quietly(|this| {
                let mut edits = Vec::new();
                this.planning = true;
                this.line(&function[line], &mut edits);
                this.planning = false;
                let held = this.parts((&function[line].text, code), &sum, &edits);
                this.bools.take();
                this.places.take();
                this.enum_arguments.take();
                held
            });
            if let Some(held) = held {
                self.held.insert(name.clone(), held);
                read_with.insert(name.clone(), with);
            }
        }
    }

    /// What `*p` or `p[4]` reads or writes, where `start..end` is `p`, a
    /// variable declared as a pointer to numbers.
    fn through_pointer(&self, code: &str, start: usize, end: usize) -> Option<Touched> {
        let element = |name: &str| match self.decls.get(name)?.declared.as_ref()? {
            fields::Declared::Pointer { element, .. } => Some(element.clone()),
            _ => None,
        };
        let spelled = element(&code[start..end])?;
        let (delta, from, to) = if code[end..].starts_with('[') {
            let access = linear::access(code, start, self, element)?;
            let [term] = access.sum.terms.as_slice() else {
                return None;
            };
            (term.scale == 1 && (term.start, term.end) == (start, end)).then_some((
                access.sum.offset,
                start,
                access.end,
            ))?
        } else {
            // `*p`, and no product, no declaration and no member of `*p`.
            let before = code[..start].strip_suffix('*')?.trim_end();
            let operand = before.is_empty()
                || before.ends_with("return")
                || before.ends_with(|last: char| "=(,+-*/%&|^<>!~?:;{[".contains(last));
            if !operand || code[end..].starts_with(['.', '(']) || code[end..].starts_with("->") {
                return None;
            }
            (0, before.len(), end)
        };
        let size = fields::spelling_bytes(&spelled)?;
        Some(Touched {
            delta,
            ..touched(size, self.read_of(&spelled)?, moved(code, from, to))
        })
    }

    /// What the loads and stores through the variable `name` read and write,
    /// and whether the text does nothing else with it but hand it on.
    fn touched_through(&self, name: &str, codes: &[String]) -> (Vec<Touched>, bool) {
        // A declaration without a value is no use.
        let used = |code: &&String| code.contains(name) && !own::declares(code, name);
        let (out, uses, known) = self.uses_through(name, codes.iter().filter(used));
        // One of the uses is the line that gives it its value.
        (out, uses > 1 && uses == known + 1)
    }

    /// What is read and written through the variable `name`, how often the
    /// text has it, and how many of these are such accesses or hand it on.
    pub(super) fn uses_through<'t>(
        &self,
        name: &str,
        codes: impl Iterator<Item = &'t String>,
    ) -> (Vec<Touched>, usize, usize) {
        let mut out: Vec<Touched> = Vec::new();
        let (mut uses, mut known) = (0, 0);
        for code in codes.filter(|code| code.contains(name)) {
            for (start, _) in code.match_indices(name) {
                let end = start + name.len();
                let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
                if code[..start].bytes().last().is_some_and(word)
                    || code[end..].bytes().next().is_some_and(word)
                {
                    continue;
                }
                uses += 1;
                known += usize::from(handed(code, start, end));
                if let Some(one) = self.through_pointer(code, start, end) {
                    known += 1;
                    if !out.contains(&one) {
                        out.push(one);
                    }
                }
            }
            for (start, _) in code.match_indices("*(") {
                let Some(access) = linear::access(code, start, self, |_| None) else {
                    continue;
                };
                let [term] = access.sum.terms.as_slice() else {
                    continue;
                };
                let (from, to) = bare(code, term.start, term.end, &["(uint64_t)"]);
                if term.scale != 1 || &code[from..to] != name {
                    continue;
                }
                let read = fields::spelling_bytes(&access.spelled)
                    .and_then(|size| Some((size, self.read_of(&access.spelled)?)));
                let one = read.map(|(size, read)| Touched {
                    delta: access.sum.offset,
                    ..touched(size, read, moved(code, access.start, access.end))
                });
                known += usize::from(one.is_some());
                if let Some(one) = one.filter(|one| !out.contains(one)) {
                    out.push(one);
                }
            }
        }
        (out, uses, known)
    }

    /// The access through a variable that holds a sum in the forms
    /// [`linear::access`] does not read: `v1->field_18`, `*v1`.
    fn held_access(&self, code: &str, start: usize) -> Option<linear::Access> {
        let load = code[start..].starts_with('*');
        let from = start + usize::from(load);
        let length = code[from..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(code.len() - from);
        let to = from + length;
        let name = &code[from..to];
        if !self.sums_through(name) || !self.held.contains_key(name) {
            return None;
        }
        let mut sum = Sum {
            offset: 0,
            terms: vec![Term {
                scale: 1,
                start: from,
                end: to,
                wide: true,
            }],
        };
        let after = &code[to..];
        if load {
            let fields::Declared::Pointer { element, .. } =
                self.decls.get(name)?.declared.as_ref()?
            else {
                return None;
            };
            return (unary_star(&code[..from])
                && !declarator(code, from, to)
                && !after.starts_with(['[', '(', '.'])
                && !after.starts_with("->"))
            .then(|| linear::Access {
                start,
                end: to,
                spelled: element.clone(),
                sum,
            });
        }
        let field = after.strip_prefix("->")?;
        let length = field
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(field.len());
        let (field, rest) = field.split_at(length);
        if rest.starts_with(['[', '(', '.']) || rest.starts_with("->") {
            return None;
        }
        sum.offset = i64::from_str_radix(field.strip_prefix("field_")?, 16).ok()?;
        let (size, read) = self.inferred(name, field)?;
        Some(linear::Access {
            start,
            end: to + 2 + length,
            spelled: declared_spelling(size, read),
            sum,
        })
    }

    /// Whether what `start..end` shows can be shown anew: every edit in it
    /// is whole in it, and nothing later counts on one of them.
    pub(super) fn whole(&self, start: usize, end: usize, edits: &[LineEdit]) -> bool {
        !edits.iter().any(|edit| {
            let inside = start <= edit.start && edit.end <= end;
            !inside && edit.start < end && start < edit.end
        }) && !self
            .bools
            .borrow()
            .iter()
            .any(|bool| start <= bool.start && bool.end <= end)
    }

    /// Forgets what was noted of the text inside `start..end`, shown anew.
    fn forget(&self, start: usize, end: usize) {
        let inside = |from: usize, to: usize| start <= from && to <= end;
        self.plain
            .borrow_mut()
            .retain(|pointer| !inside(pointer.start, pointer.end));
        self.float_reads
            .borrow_mut()
            .retain(|read| !inside(read.start, read.end));
        self.places
            .borrow_mut()
            .retain(|place| !inside(place.start, place.end));
    }

    /// Shows the loads and stores of the line through a computed address as
    /// the place they reach, and such an address as that of the place.
    pub(super) fn computed_places(&mut self, text: &str, edits: &mut Vec<LineEdit>) {
        if self.planning
            || self.abi.pointer_size != 8
            || self.vars.is_empty() && self.globals.is_empty()
            || self.held.is_empty() && !text.contains(" + ") && !text.contains('[')
        {
            return;
        }
        let Some(code) = operand::code(text) else {
            return;
        };
        let bytes = code.as_bytes();
        let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        // The accesses inside others are to the right of where those start.
        for start in (0..bytes.len()).rev() {
            let load = bytes[start] == b'*'
                && bytes
                    .get(start + 1)
                    .is_some_and(|next| *next == b'(' || word(*next));
            let name = word(bytes[start]) && (start == 0 || !word(bytes[start - 1]));
            if !(load || name) {
                continue;
            }
            let placed = self
                .places
                .borrow()
                .iter()
                .any(|place| place.start == start);
            if placed && self.number_pointers.is_empty() {
                continue;
            }
            let decls = &self.decls;
            let Some(access) = linear::access(&code, start, self, |name| {
                match decls.get(name)?.declared.as_ref()? {
                    fields::Declared::Pointer { element, .. } => Some(element.clone()),
                    _ => None,
                }
            })
            .or_else(|| self.held_access(&code, start)) else {
                continue;
            };
            // `*p` of a pointer to a number that holds the address of a
            // member is that member.
            if placed && !self.holds_place(&code, &access.sum) {
                continue;
            }
            // `p[i]` of a `float *p` is read as it stands.
            if !load
                && access.sum.terms[0].start == start
                && self.scalars(&code[start..access.sum.terms[0].end])
            {
                continue;
            }
            self.computed_access(text, &code, &access, edits);
        }
        for step in own::moves(&code) {
            let (from, to) = bare(&code, step.value.0, step.value.1, &[]);
            let place = &code[step.place.0..step.place.1];
            let (touched, all) = self.touched.get(place).cloned().unwrap_or_default();
            // An address stored into memory is whole.
            let open = is_identifier(place) && !all;
            let pointer = self
                .decls
                .get(place)
                .and_then(|decl| decl.declared.as_ref())
                .map(fields::Declared::spelled)
                .filter(|spelled| spelled.ends_with('*'));
            self.computed_address(text, &code, (from, to), (&touched, open, pointer), edits);
        }
    }

    /// Whether what the variable `name` holds may stand for it: it has no
    /// type of its own, or only that of the numbers it points to.
    fn sums_through(&self, name: &str) -> bool {
        !self.vars.contains_key(name) || self.number_pointers.contains(name)
    }

    /// Whether `sum` is a pointer to numbers that holds a sum, and nothing
    /// else.
    fn holds_place(&self, code: &str, sum: &Sum) -> bool {
        let [term] = sum.terms.as_slice() else {
            return false;
        };
        let (from, to) = bare(code, term.start, term.end, &["(uint64_t)"]);
        let name = &code[from..to];
        self.number_pointers.contains(name) && self.held.contains_key(name)
    }

    /// Whether `name` is typed as a pointer to anything but a structure.
    fn scalars(&self, name: &str) -> bool {
        self.vars.get(name).is_some_and(|var| {
            matches!(self.strip(&var.ty), Ty::Pointer { to, .. } if self.aggregate(&to).is_none())
        })
    }

    fn computed_access(
        &mut self,
        text: &str,
        code: &str,
        access: &linear::Access,
        edits: &mut Vec<LineEdit>,
    ) -> Option<()> {
        let (start, end) = (access.start, access.end);
        let spelled = access.spelled.as_str();
        if spelled.ends_with("128_t") || spelled.starts_with("__m128") {
            return None;
        }
        let size = fields::spelling_bytes(spelled)?;
        let read = self.read_of(spelled)?;
        if !self.whole(start, end, edits) {
            return None;
        }
        let (member, ty) = self.place_of(
            (text, code),
            &access.sum,
            Some(size),
            (&[touched(size, read, moved(code, start, end))], false),
            edits,
        )?;
        if spelled.ends_with('*') && !matches!(self.strip(&ty), Ty::Pointer { .. }) {
            return None;
        }
        self.forget(start, end);
        let shown = self.exact(text, start, end, member, &ty, read, spelled)?;
        own::replace(edits, text, start, end, shown, "field").then_some(())
    }

    /// An address given to a variable: a sum behind at most a conversion to
    /// a pointer.
    fn computed_address(
        &mut self,
        text: &str,
        code: &str,
        (mut from, mut to): (usize, usize),
        (touched, open, pointer): (&[Touched], bool, Option<String>),
        edits: &mut Vec<LineEdit>,
    ) -> Option<()> {
        let mut cast = false;
        if code[from..to].starts_with('(')
            && operand::operators(code, from, to).is_empty()
            && let Some(close) = code[from..to].find(')')
            && code[from..from + close].ends_with('*')
        {
            from += close + 1;
            cast = true;
        }
        // The group a conversion takes goes with the sum in it.
        let start = from;
        let end = to;
        (from, to) = bare(code, from, to, &[]);
        if operand::operators(code, from, to).is_empty() {
            return None;
        }
        let sum = linear::sum(code, from, to, self)?;
        if sum.terms.len() < 2 && sum.offset <= 0 || !self.whole(start, end, edits) {
            return None;
        }
        let (place, ty) = self.place_of((text, code), &sum, None, (touched, open), edits)?;
        // `&p[i]` is the pointer itself for `*p`.
        if place.starts_with('*') {
            return None;
        }
        let ty = Ty::Pointer {
            to: Box::new(ty),
            size: 8,
            reference: false,
        };
        let address = format!("&{place}");
        let shown = if cast {
            address.clone()
        } else if linear::is_pointer(code, from, to, self) {
            // `p + i * 3` of a `float *p`, given to such a variable.
            format!("({}){address}", pointer?)
        } else {
            format!("(uint64_t){address}")
        };
        self.forget(start, end);
        self.places.borrow_mut().push(own::Place {
            start,
            end,
            member: address,
            ty,
            read: Read::Integer { signed: false },
            bytes: 8,
        });
        own::replace(edits, text, start, end, shown, "field").then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::flagged_texts;
    use super::*;

    /// `for (i = 0; i < 8; i++) c[i].state = 0;` with the scaled counter in
    /// a variable of the loop's body: the element is that of the counter
    /// where the counter still is what it was when the variable was made. A
    /// change before the store, also one a later run of an inner loop
    /// meets, or a jump to it leaves the sum.
    #[test]
    fn an_element_is_named_by_a_counter_nothing_changed_since() {
        let store = "        *(uint32_t*)(rdi + v2 + 4) = 0;";
        let held = "        uint64_t v2 = (uint64_t)v1 * 0x28;";
        let next = "        v1 = v1 + 1;";
        for (body, named) in [
            (&[held, store, next][..], Some("c[v1].state = 0;")),
            (
                &[
                    "        uint64_t v2 = (uint64_t)(uint32_t)(v1 + 1) * 0x28;",
                    store,
                    next,
                ],
                Some("c[(uint32_t)(v1 + 1)].state = 0;"),
            ),
            (&[held, next, store], None),
            (
                &[held, "        while (v3 < 8) {", store, next, "        }"],
                None,
            ),
            (&[held, "        f(&v1);", store, next], None),
            (&[held, "    L_2010:", store, next], None),
            (
                &[
                    "        uint64_t v2 = (uint64_t)*(uint32_t*)rsi * 0x28;",
                    "        f(rdi);",
                    store,
                    next,
                ],
                None,
            ),
        ] {
            let mut texts = vec![
                "uint64_t sub_2000(uint64_t rdi, uint64_t rsi) {",
                "    uint32_t v1 = 0;",
                "    uint32_t v3 = 0;",
                "    do {",
            ];
            texts.extend(body);
            texts.extend(["    } while (v1 < 8);", "    return v3;", "}"]);
            let shown = flagged_texts(
                Abi::SYSV_X86_64,
                &[("0x2000", "long run(struct conn *c, unsigned long k)")],
                &[],
                0x2000,
                &[],
                &texts,
                None,
            );
            match named {
                Some(named) => assert!(
                    shown.iter().any(|line| line.trim() == named),
                    "{named} in {shown:#?}"
                ),
                None => assert!(
                    shown.iter().any(|line| line.contains("+ v2 + 4) = 0;")),
                    "{shown:#?}"
                ),
            }
        }
    }

    /// The same where the variable is declared at the top, as the printer does
    /// when a jump comes past its value: the line that gives it one says what
    /// it holds, unless the line may not run or a use comes before it.
    #[test]
    fn an_element_is_named_wherever_the_scaled_counter_is_declared() {
        let store = "        *(uint32_t*)(rdi + v2 + 4) = 0;";
        let held = "        v2 = (uint64_t)v1 * 0x28;";
        let next = "        v1 = v1 + 1;";
        for (body, named) in [
            (&[held, store, next][..], true),
            (&[held, next, store], false),
            (&[store, held, next], false),
            (&[held, "    L_2010:", store, next], false),
            (
                &[
                    "        if (rsi > v1) v2 = (uint64_t)v1 * 0x28;",
                    store,
                    next,
                ],
                false,
            ),
            (
                &["        if (rsi > v1) {", held, "        }", store, next],
                false,
            ),
        ] {
            let mut texts = vec![
                "uint64_t sub_2000(uint64_t rdi, uint64_t rsi) {",
                "    uint64_t v2;",
                "    uint32_t v1 = 0;",
                "    do {",
            ];
            texts.extend(body);
            texts.extend(["    } while (v1 < 8);", "    return 0;", "}"]);
            let shown = flagged_texts(
                Abi::SYSV_X86_64,
                &[("0x2000", "long run(struct conn *c, unsigned long k)")],
                &[],
                0x2000,
                &[],
                &texts,
                None,
            );
            let member = shown.iter().any(|line| line.trim() == "c[v1].state = 0;");
            assert_eq!(member, named, "{shown:#?}");
        }
    }

    /// `p = &c[i]` made of the scaled counter, which is not used again: a
    /// store through `p` stays one through `p`, which points to an element
    /// whatever the counter is by then, in a loop or not.
    #[test]
    fn a_pointer_made_of_a_scaled_counter_outlives_the_counter() {
        let held = "        uint64_t v2 = (uint64_t)v1 * 0x28;";
        let made = "        uint32_t *v4 = (uint32_t *)(rdi + v2);";
        let store = "        v4[1] = 0;";
        let next = "        v1 = v1 + 1;";
        for (ends, repeats) in [("    } while (v1 < 8);", true), ("    }", false)] {
            for body in [
                &[held, made, store, next][..],
                &[held, made, next, store],
                &[held, made, "        f(v2);", next, store],
                &[
                    held,
                    "        uint64_t v5 = rdi + v2;",
                    "        uint32_t *v4 = (uint32_t *)(v5 + 0x28);",
                    next,
                    store,
                ],
            ] {
                let mut texts = vec![
                    "uint64_t sub_2000(uint64_t rdi, uint64_t rsi) {",
                    "    uint32_t v1 = 0;",
                    if repeats {
                        "    do {"
                    } else {
                        "    if (rsi != 0) {"
                    },
                ];
                texts.extend(body);
                texts.extend([ends, "    return v1;", "}"]);
                let shown = flagged_texts(
                    Abi::SYSV_X86_64,
                    &[("0x2000", "long run(struct conn *c, unsigned long k)")],
                    &[],
                    0x2000,
                    &[],
                    &texts,
                    None,
                );
                // The element behind another one has no type yet.
                let expected = if body.iter().any(|line| line.contains("v5")) {
                    "v4[1] = 0;"
                } else {
                    "v4->state = 0;"
                };
                assert!(
                    shown.iter().any(|line| line.trim() == expected),
                    "{expected} in {shown:#?}"
                );
            }
        }
    }

    /// `p = c + v` where `v` is a number of elements in bytes, whatever
    /// element that is: `p` points to one, and what is read through it is a
    /// member. A number that may be another one names none.
    /// `keep(c); c->state = 0;` where the call takes the register `c` is in:
    /// what is read back from the frame is what was kept there. A callee that
    /// is given `&x.link` may go back to `x.own`: that it does not is said.
    #[test]
    fn a_pointer_read_back_from_the_frame_has_the_type_of_what_was_kept() {
        const CLAUSE: &str = "what is given an address in a frame writes no pointer kept there";
        // What the call is given, a line before it, and after the header.
        for (given, before, header, named, said) in [
            ("rsi", "", "", true, false),
            ("rsp - 0x10", "", "", true, true),
            ("rsp - 0x20", "", "", false, false),
            ("rsp - 0x28", "", "", false, false),
            (
                "rsi",
                "if (rsi > 8) *(uint64_t*)(rsp - 0x20) = 0;",
                "",
                false,
                false,
            ),
            ("rsi", "if (rsi > 8) return 0;", "", true, false),
            ("rsi", "*(uint64_t*)(rsp - 0x20) = 0;", "", true, false),
            ("rsi", "*(uint64_t*)(rsp - 0x20) = rsi;", "", false, false),
            ("rsi", "*(uint32_t*)(rsp - 0x1c) = 0;", "", false, false),
            (
                "rsi",
                "*(uint8_t*)(rsp - 0x40 + rsi) = 0;",
                "",
                false,
                false,
            ),
            ("rsi", "", "// try region 1 begins: handler 1", false, false),
        ] {
            let before = format!("    {before}");
            let header = format!("    {header}");
            let call = format!("    sub_9000({given});");
            let texts = [
                "uint64_t sub_2000(uint64_t rdi, uint64_t rsi) {",
                &header,
                "    *(uint64_t*)(rsp - 0x20) = rdi;",
                &before,
                &call,
                "    uint64_t v1 = *(uint64_t*)(rsp - 0x20);",
                "    *(uint32_t*)(v1 + 4) = 0;",
                "    return 0;",
                "}",
            ];
            let shown = flagged_texts(
                Abi::SYSV_X86_64,
                &[("0x2000", "long run(struct conn *c, unsigned long k)")],
                &[],
                0x2000,
                &[],
                &texts,
                None,
            );
            let line = shown[6].trim() == "v1->state = 0;";
            assert_eq!(line, named, "{given} {before} {header}: {shown:#?}");
            let clause = shown.iter().any(|line| line.contains(CLAUSE));
            assert_eq!(clause, said, "{given} {before}: {shown:#?}");
        }
    }

    #[test]
    fn a_scaled_count_in_a_variable_gives_the_address_of_an_element() {
        let store = "        *(uint32_t*)(v2 + 4) = 0;";
        for (count, change, named) in [
            ("uint64_t v1 = 0", "v1 += 0x28;", true),
            ("uint64_t v1 = 0", "v1 += 0x50;", true),
            ("uint64_t v1 = 0", "v1 = v1 + 0x28;", true),
            ("uint64_t v1 = 0", "v1 = rsi * 0x28;", true),
            ("uint64_t v1 = (uint64_t)v3 * 0x28", "v3++;", true),
            ("uint64_t v1 = (uint64_t)v3 * 0x28 + 0x28", "v3++;", true),
            // Half an element, and a sum that is none.
            ("uint64_t v1 = 0", "v1 += 0x14;", false),
            ("uint64_t v1 = (uint64_t)v3 * 0x28 + 0x14", "v3++;", false),
            // The product of 32 bits may be cut off.
            ("uint64_t v1 = v3 * 0x28", "v3++;", false),
            ("uint32_t v1 = 0", "v1 += 0x28;", false),
            // Another value, one a callee may write, and a shift down.
            ("uint64_t v1 = 0", "v1 = rsi;", false),
            ("uint64_t v1 = rsi", "v1 += 0x28;", false),
            ("uint64_t v1 = 0", "sub_9000(&v1);", false),
            ("uint64_t v1 = 0", "v1 >>= 0x28;", false),
        ] {
            let count = format!("    {count};");
            let change = format!("        {change}");
            let texts = [
                "uint64_t sub_2000(uint64_t rdi, uint64_t rsi) {",
                "    uint32_t v3 = 0;",
                &count,
                "    do {",
                "        uint64_t v2 = rdi + v1;",
                store,
                &change,
                "    } while (v3 < 8);",
                "    return v3;",
                "}",
            ];
            let shown = flagged_texts(
                Abi::SYSV_X86_64,
                &[("0x2000", "long run(struct conn *c, unsigned long k)")],
                &[],
                0x2000,
                &[],
                &texts,
                None,
            );
            let line = shown[5].trim();
            assert_eq!(
                line == "v2->state = 0;",
                named,
                "{count} {change}: {line} in {shown:#?}"
            );
        }
    }
}
