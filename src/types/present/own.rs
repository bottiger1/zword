//! Places and locals shown in their own types.
//!
//! The stored text loads and stores the bits of a `float` member as an
//! integer (`*(uint32_t*)&a->x = 0x3f800000`) and keeps a pointer it
//! follows in a `uint64_t`. Where the types say what such a place is and
//! the statement only moves its value, it is shown as a move of that type:
//!
//! - `a->x = 1.0f;` for a normal number's or a zero's bits, `a->x = b->x;`
//!   for a copy between two places of one floating-point type (members, and
//!   in the readable view those of the stack objects it declares),
//!   `a->x = y;` for the bits of a value that is one already. SSE moves
//!   copy every bit, and so does an assignment of one type. A NaN's, an
//!   infinity's or a subnormal number's bits stay an integer: what the
//!   code stores there is likely no number;
//! - `struct node *v1 = p->next;` for a variable the text declares as an
//!   integer or as a pointer to something else, when a type reached it
//!   ([`super::super::flow`]) and every use can be written with it: read
//!   through as `v1->x`, converted back (`(uint64_t)v1 + 0x18`) wherever
//!   the text computes with its address;
//! - `float v2 = p->x;` for a variable whose one value is a `float` or
//!   `double` place and that the text reads as that number, and for one
//!   that takes the XMM0 a call left and is read as that number alone.

use super::*;

/// A place the types name on the line at hand: where the stored text spells
/// it, and what is shown for it.
#[derive(Debug, Clone)]
pub(super) struct Place {
    pub start: usize,
    pub end: usize,
    pub member: String,
    pub ty: Ty,
    pub read: Read,
    /// The bytes the text reads or writes.
    pub bytes: u64,
}

/// An argument a callee's prototype gives an enum.
#[derive(Debug, Clone)]
pub(super) struct EnumArgument {
    pub start: usize,
    pub end: usize,
    pub ty: Ty,
    /// The function called; None through a pointer.
    pub callee: Option<u64>,
}

/// How the text loads and stores the bits of a number in the frame, the type
/// of that number and its bytes; and how it is shown.
const FRAME_BITS: [(&str, &str, u64); 2] = [
    ("*(uint32_t*)(", "float", 4),
    ("*(uint64_t*)(", "double", 8),
];
const FRAME_NUMBER: [&str; 2] = ["*(float*)(", "*(double*)("];

/// How many conversions of a variable to one class are written as its type.
const CASTS: usize = 3;

/// What a call left in XMM0, as the text reads it whole.
pub(super) const XMM0: &str = "__result_xmm0()";

/// How the text reads the number in the low lane of a variable that holds an
/// XMM register: what stands before its name and after it, and the bytes.
const LANES: [(&str, &str, u64); 4] = [
    ("_mm_cvtss_f32((__m128)", ")", 4),
    ("_mm_cvtsd_f64((__m128d)", ")", 8),
    ("__float_from_bits((uint32_t)", ")", 4),
    ("__double_from_bits((uint64_t)", ")", 8),
];

/// How the text makes a `float` and a `double` of its bits.
const FROM_BITS: [&str; 2] = ["__float_from_bits(", "__double_from_bits("];

/// `float` or `double`.
fn scalar(size: u64) -> Ty {
    Ty::Base {
        name: (if size == 4 { "float" } else { "double" }).to_owned(),
        encoding: Encoding::Float,
        size: size as u32,
    }
}

/// Where the integer starts that the text takes of the variable at
/// `start..end`, `(uint32_t)v1`, where `edits` make a number of its bits,
/// `__float_from_bits(` before it and `)` after it: those edits go, and what
/// shows the variable in its place says the same.
fn converted(
    edits: &mut Vec<LineEdit>,
    code: &str,
    (start, end): (usize, usize),
    from_bits: &str,
) -> Option<usize> {
    let cast = if from_bits == FROM_BITS[0] {
        "(uint32_t)"
    } else {
        "(uint64_t)"
    };
    let from = code[..start].strip_suffix(cast)?.len();
    let open = (edits.iter())
        .position(|edit| (edit.start, edit.end) == (from, from) && edit.text == from_bits)?;
    let close =
        (edits.iter()).position(|edit| (edit.start, edit.end) == (end, end) && edit.text == ")")?;
    edits.remove(open.max(close));
    edits.remove(open.min(close));
    Some(from)
}

/// Where the note before the argument at `start` of `text` starts, and the
/// register it names: `/*xmm1*/ v2`.
fn xmm_note(text: &str, start: usize) -> Option<(usize, &str)> {
    let note = text[..start].strip_suffix("*/ ")?;
    let from = note.rfind("/*")?;
    let register = &note[from + 2..];
    (register
        .strip_prefix("xmm")?
        .bytes()
        .all(|b| b.is_ascii_digit()))
    .then_some((from, register))
}

/// What a variable is declared as in place of the stored declaration.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Own {
    /// A pointer to what its type points to.
    Pointer,
    /// A `float` (4) or `double` (8).
    Float(u64),
    /// An enum the variable was loaded from a place of; the integer type
    /// the stored text declares it with.
    Enum(String),
    /// An enum the variable holds constants of alone
    /// ([`Context::enum_variables`]).
    Constant,
}

#[derive(Debug, Clone)]
pub(super) struct Retyped {
    pub ty: Ty,
    pub own: Own,
}

/// Whether `name` is one of the printer's own variables (`v12`).
pub(super) fn is_value(name: &str) -> bool {
    name.strip_prefix('v')
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The places the printer's own variables stand in `code`
/// ([`operand::code`]).
fn values(code: &str) -> Vec<(usize, usize)> {
    named(code, &[])
}

/// As [`values`], with the places of the `registers` that are parameters.
fn named(code: &str, registers: &[&str]) -> Vec<(usize, usize)> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if !word(bytes[at]) {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && word(bytes[at]) {
            at += 1;
        }
        if (is_value(&code[start..at]) || registers.contains(&&code[start..at]))
            && !code[..start].ends_with("->")
            && !code[..start].ends_with('.')
        {
            out.push((start, at));
        }
    }
    out
}

/// Where the declaration on the line `code` names its first variable: a
/// type of plain words, `*`s after it (`uint64_t v1, v2;`, `struct s *v3 =
/// ...;`). None for any other statement.
fn declaration(code: &str) -> Option<usize> {
    let lead = code.len() - code.trim_start().len();
    let stop = code.find(['=', ',', ';', '(', '[']).unwrap_or(code.len());
    let head = code[lead..stop].trim_end();
    let name = head
        .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_')
        .len();
    let ty = head[..name].trim_end_matches('*');
    let first = ty.split(' ').next()?;
    let words = ty.strip_suffix(' ')?;
    (name < head.len()
        && !words.is_empty()
        && words.bytes().all(|b| word(b) || b == b' ')
        && !matches!(
            first,
            "return" | "else" | "goto" | "case" | "do" | "extern" | "static"
        ))
    .then_some(lead + name)
}

/// The names a declaration without a value lists (`uint32_t *v1, *v2;`),
/// with the `*`s before each.
fn declared(code: &str, first: usize) -> Option<Vec<(String, String)>> {
    let list = code[first..].trim_end().strip_suffix(';')?;
    let stars = code[..first].len() - code[..first].trim_end_matches('*').len();
    list.split(',')
        .enumerate()
        .map(|(index, name)| {
            let name = name.trim();
            let bare = name.trim_start_matches('*');
            let stars = if index == 0 {
                stars
            } else {
                name.len() - bare.len()
            };
            (!bare.is_empty() && bare.bytes().all(word))
                .then(|| ("*".repeat(stars), bare.to_owned()))
        })
        .collect()
}

/// Whether `code` is a declaration that lists `name` and gives no value.
pub(super) fn declares(code: &str, name: &str) -> bool {
    declaration(code)
        .and_then(|first| declared(code, first))
        .is_some_and(|names| names.iter().any(|(_, declared)| declared == name))
}

/// An assignment that is a statement of its own.
#[derive(Debug, Clone, Copy)]
pub(in crate::types) struct Move {
    pub place: (usize, usize),
    pub value: (usize, usize),
    /// The place is a variable declared here.
    pub declares: bool,
}

/// The plain assignments of the line `code` whose value goes nowhere else,
/// a declared variable's first value among them.
pub(in crate::types) fn moves(code: &str) -> Vec<Move> {
    let mut out: Vec<Move> = Vec::new();
    if let Some(first) = declaration(code)
        && let Some(equals) = code[first..].find(" = ").map(|at| first + at)
        && code[first..equals].bytes().all(word)
        && let Some(semi) = code.trim_end().strip_suffix(';').map(str::len)
        && !code[equals..semi].contains(';')
    {
        out.push(Move {
            place: (first, equals),
            value: (equals + 3, semi),
            declares: true,
        });
        return out;
    }
    for store in stores(code) {
        let before = code[..store.place.0].trim_end();
        let balanced = before.matches('(').count() == before.matches(')').count();
        let opens = before.is_empty()
            || before.ends_with([';', '{', '}'])
            || before.ends_with(" else")
            || before == "else"
            || before.ends_with(':') && before.trim_start().starts_with("case ")
            || before.ends_with(')')
                && ["if (", "} else if (", "else if ("]
                    .iter()
                    .any(|word| before.trim_start().starts_with(word));
        if store.operator == "="
            && balanced
            && opens
            && code[store.value.1..].trim_start().starts_with(';')
        {
            out.push(Move {
                place: store.place,
                value: store.value,
                declares: false,
            });
        }
    }
    out
}

/// The assignments in a condition of the line `code` whose value is only
/// compared with null: `if (a && (v = p->next) != 0)`.
fn null_moves(code: &str) -> Vec<Move> {
    stores(code)
        .into_iter()
        .filter(|store| {
            let before = &code[..store.place.0];
            let after = &code[store.value.1..];
            store.operator == "="
                && ["((", "&& (", "|| ("]
                    .iter()
                    .any(|open| before.ends_with(open))
                && [") != 0", ") == 0"].iter().any(|test| {
                    after.strip_prefix(test).is_some_and(|rest| {
                        [")", " && ", " || "]
                            .iter()
                            .any(|then| rest.starts_with(then))
                    })
                })
        })
        .map(|store| Move {
            place: store.place,
            value: store.value,
            declares: false,
        })
        .collect()
}

/// The integer literals the value `at..end` of `code` may be: the whole
/// value, or the arms of one conditional (`c ? 3 : 4`), under integer
/// casts and parentheses, with the bytes the narrowest cast keeps; and
/// whether the value is nothing else.
pub(super) fn literals(
    code: &str,
    mut at: usize,
    mut end: usize,
) -> (Vec<(usize, usize, Option<u64>)>, bool) {
    let mut width: Option<u64> = None;
    loop {
        end = at + code[at..end].trim_end().len();
        at += code[at..end].len() - code[at..end].trim_start().len();
        // Integer casts.
        if let Some(close) = code[at..end]
            .strip_prefix('(')
            .and_then(|rest| rest.find(')'))
            && let spelled = &code[at + 1..at + 1 + close]
            && let Some(size) = cast_size(spelled).filter(|_| spelled.contains("int"))
            && operand::operators(code, at, end).is_empty()
        {
            width = Some(width.map_or(size, |width| width.min(size)));
            at += close + 2;
            continue;
        }
        // Parentheses around the whole value.
        if code[at..end].starts_with('(')
            && code[at..end].ends_with(')')
            && operand::enclosing(code, at + 1, at + 1)
                .is_ok_and(|found| found.is_some_and(|(_, close)| close + 1 == end))
        {
            at += 1;
            end -= 1;
            continue;
        }
        break;
    }
    if at < end && literal_value(&code[at..end]).is_some() {
        return (vec![(at, end, width)], true);
    }
    let operators = operand::operators(code, at, end);
    let conditions: Vec<_> = operators
        .iter()
        .filter(|operator| matches!(operator.text, "?" | ":"))
        .collect();
    let assigned = operators
        .iter()
        .any(|operator| operator.precedence() == operand::ASSIGN);
    let mut out = Vec::new();
    let mut whole = false;
    if let [question, colon] = conditions.as_slice()
        && question.text == "?"
        && colon.text == ":"
        && !assigned
    {
        whole = true;
        for (from, to) in [(question.end(), colon.at), (colon.end(), end)] {
            let from = from + code[from..to].len() - code[from..to].trim_start().len();
            let to = from + code[from..to].trim_end().len();
            if from < to && literal_value(&code[from..to]).is_some() {
                out.push((from, to, width));
            } else {
                whole = false;
            }
        }
    }
    (out, whole)
}

impl EnumValues {
    /// The enum's constants of one bit, where it is one of flags: nothing
    /// says so but its values. An enum that counts (`0, 1, 2, 3`) has the
    /// bits of some and is none.
    fn bits(&self) -> Vec<(&str, u64)> {
        let mut single: Vec<(&str, u64)> = Vec::new();
        let mut mixed = 0usize;
        let mut known: BTreeSet<u64> = BTreeSet::new();
        for (name, value) in &self.enumerators {
            // Two names for one value are one constant.
            let Ok(value) = u64::try_from(*value) else {
                return Vec::new();
            };
            if value == 0 || !known.insert(value) {
                continue;
            }
            if value.is_power_of_two() {
                single.push((name, value));
            } else {
                mixed += 1;
            }
        }
        let counts = known.len() > 2 && known.last() == Some(&(known.len() as u64));
        if counts || mixed >= single.len() {
            return Vec::new();
        }
        single
    }

    /// `value` as the names of its bits (`A | B`), where the enum is one of
    /// flags and its constants cover the value exactly. A constant of the
    /// value itself is not looked for.
    pub(super) fn flags(&self, value: u64) -> Option<String> {
        if value == 0 || value.is_power_of_two() || value > i32::MAX as u64 {
            return None;
        }
        let mut left = value;
        let mut names = Vec::new();
        for (name, bit) in self.bits() {
            if left & bit != 0 {
                left &= !bit;
                names.push(crate::ident::display(name).into_owned());
            }
        }
        (left == 0).then(|| names.join(" | "))
    }
}

/// What the function's text does with one of its variables.
#[derive(Default)]
pub(super) struct Uses {
    /// How many times it is declared.
    pub declared: usize,
    /// The assignments of it that are statements, by line.
    pub moves: Vec<(usize, Move)>,
    /// Every other occurrence, by line.
    pub others: Vec<(usize, usize, usize)>,
}

/// The code of each line of the function, and the uses of its variables.
pub(super) fn uses(
    function: &[SourceLine],
    registers: &[&str],
) -> Option<(Vec<String>, BTreeMap<String, Uses>)> {
    let mut codes: Vec<String> = Vec::with_capacity(function.len());
    let mut uses: BTreeMap<String, Uses> = BTreeMap::new();
    for (index, line) in function.iter().enumerate() {
        let code = operand::code(&line.text)?;
        let found = moves(&code);
        let listed = declaration(&code)
            .filter(|_| found.is_empty())
            .and_then(|first| declared(&code, first));
        for (start, end) in named(&code, registers) {
            let entry = uses.entry(code[start..end].to_owned()).or_default();
            if let Some(step) = found.iter().find(|step| step.place == (start, end)) {
                entry.declared += usize::from(step.declares);
                entry.moves.push((index, *step));
            } else if listed.is_some() {
                entry.declared += 1;
            } else {
                entry.others.push((index, start, end));
            }
        }
        codes.push(code);
    }
    Some((codes, uses))
}

/// The register `value` takes the low lane of (`(uint32_t)xmm1`), with the
/// integer it is taken as and its bytes.
fn low_lane_of(value: &str) -> Option<(&str, &'static str, u64)> {
    [("uint32_t", 4), ("uint64_t", 8)]
        .into_iter()
        .find_map(|(spelled, size)| {
            let register = value
                .strip_prefix('(')?
                .strip_prefix(spelled)?
                .strip_prefix(')')?;
            Some((register, spelled, size))
        })
}

/// Whether the type `rendered` stands whole before the name it declares
/// (`struct Node<bool (*)(int)> *p`): no array and no pointer to a function,
/// whose brackets go around the name. Those of a template's arguments are
/// part of the class's name.
fn before_name(rendered: &str) -> bool {
    let mut depth = 0usize;
    for c in rendered.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth == 0 => return false,
            '>' => depth -= 1,
            '(' | '[' if depth == 0 => return false,
            _ => {}
        }
    }
    depth == 0
}

impl Context<'_> {
    /// The variables `solved` types on single lines only, where all of these
    /// are one class: typed with it for [`Self::plan_locals`], and undone by
    /// [`Self::settle_by_line`].
    pub(super) fn one_by_line(&mut self, solved: &flow::Solved, held: Option<&str>) -> Vec<String> {
        let mut found = Vec::new();
        for (name, lines) in &solved.lines {
            if held == Some(name)
                || self.vars.contains_key(name)
                || solved.replaced.contains_key(name)
            {
                continue;
            }
            let mut types = lines.values().map(|fact| &fact.ty);
            let Some(ty) = types.next() else {
                continue;
            };
            let class = matches!(self.strip(ty), Ty::Pointer { to, .. }
                if self.aggregate(&to).is_some());
            if !class || !types.all(|other| flow::Stated::same(self, other, ty)) {
                continue;
            }
            let var = Var {
                name: None,
                ty: ty.clone(),
                source: PROPAGATED.to_owned(),
            };
            self.vars.insert(name.clone(), var);
            found.push(name.clone());
        }
        found
    }

    /// Declares those of `names` ([`Self::one_by_line`]) with their class that
    /// are read through at least [`CASTS`] times on the lines it is shown for,
    /// and there more often than on the others, which convert them back; not
    /// one that is also given a number, or what a register held.
    /// No line says more than before of what the variable holds.
    pub(super) fn settle_by_line(
        &mut self,
        function: &[SourceLine],
        names: Vec<String>,
        solved: &flow::Solved,
    ) {
        for name in &names {
            self.vars.remove(name);
        }
        if !names.iter().any(|name| self.retyped.contains_key(name)) {
            return;
        }
        let read = uses(function, store::argument_registers(&self.abi));
        for name in names {
            if !self.retyped.contains_key(&name) {
                continue;
            }
            let (mut shown, mut others) = (0, 0);
            if let (Some((codes, uses)), Some(lines)) = (&read, solved.lines.get(&name))
                && let Some(uses) = uses.get(&name)
            {
                for &(line, start, end) in &uses.others {
                    if pointer_use(&codes[line], start, end).is_some() {
                        match lines.contains_key(&line) {
                            true => shown += 1,
                            false => others += 1,
                        }
                    }
                }
            }
            // A number among its values (a call's, a constant), or what a
            // register held, says that the variable is more than one of the
            // source's.
            let stored = (self.decls.get(&name))
                .and_then(|decl| decl.declared.as_ref())
                .map(|declared| format!("({})", declared.spelled()));
            let foreign = read.as_ref().is_some_and(|(codes, uses)| {
                let Some(uses) = uses.get(&name) else {
                    return false;
                };
                uses.moves.iter().any(|&(line, step)| {
                    let value = codes[line][step.value.0..step.value.1].trim();
                    let value = (stored.as_deref())
                        .and_then(|cast| value.strip_prefix(cast))
                        .unwrap_or(value);
                    let inner = (value.strip_prefix('('))
                        .and_then(|inner| inner.strip_suffix(')'))
                        .unwrap_or(value);
                    // A sum has a base that is an address, a product or a
                    // shift is an offset or an index.
                    let number = [value, inner].iter().any(|value| {
                        operand::operators(value, 0, value.len())
                            .iter()
                            .any(|operator| !matches!(operator.text, "+" | "-" | "?" | ":"))
                    });
                    // Fewer bytes than an address has.
                    let narrow = ["*(uint8_t*)", "*(uint16_t*)", "*(uint32_t*)", "*(int32_t*)"]
                        .iter()
                        .any(|load| value.starts_with(load))
                        || self
                            .integer_widths
                            .get(value)
                            .is_some_and(|width| *width < 8)
                        || (value.split_once("->"))
                            .and_then(|(base, field)| self.inferred(base, field))
                            .is_some_and(|(bytes, _)| bytes < 8);
                    if number || narrow || uses.moves.len() == 1 {
                        return number || narrow;
                    }
                    if is_identifier(value) {
                        return !is_value(value)
                            && !self.decls.contains_key(value)
                            && !self.vars.contains_key(value);
                    }
                    literal_value(value).is_some_and(|value| value != 0)
                        || ["(uint8_t)", "(uint16_t)", "(uint32_t)", "(int32_t)"]
                            .iter()
                            .any(|cast| value.starts_with(cast))
                        || value.ends_with(')') && !self.gives_pointer(&function[line], step.value)
                })
            });
            if !foreign && shown >= CASTS && shown > others {
                self.by_line.insert(name);
            } else {
                self.retyped.remove(&name);
            }
        }
    }

    /// Whether the one direct call in `from..to` of `line` is of a function
    /// that returns a pointer.
    fn gives_pointer(&self, line: &SourceLine, (from, to): (usize, usize)) -> bool {
        let mut calls = (line.tokens.iter())
            .filter(|token| (from..to).contains(&(token.start as usize)))
            .filter_map(called);
        let Some(address) = calls.next() else {
            return false;
        };
        calls.next().is_none()
            && self
                .callee_signature(address)
                .and_then(|signature| signature.ret)
                .is_some_and(|ret| matches!(self.strip(&ret), Ty::Pointer { .. }))
    }

    /// Whether the text declares `ident` with its own type now: a parameter
    /// of the prototype, or a variable declared anew.
    pub(super) fn own_declaration(&self, ident: &str) -> bool {
        self.header == Header::Prototype && self.typed_params.contains(&ident)
            || self
                .retyped
                .get(ident)
                .is_some_and(|retyped| retyped.own == Own::Pointer)
    }

    /// Whether a pointer to `pointee` is one to the number `element` of the
    /// stored text without a conversion.
    fn is_element(&self, pointee: &Ty, element: &str) -> bool {
        if self.qualifiers(pointee) != Some((false, false)) {
            return false;
        }
        let ty = self.strip(pointee);
        self.fixed_width(&ty) == Some(element)
            || matches!(&ty, Ty::Base { name, .. } if name == element)
    }

    /// The pointer types the text declares variables with.
    pub(super) fn declared_pointers(&self) -> BTreeMap<String, String> {
        (self.retyped.iter())
            .filter(|(_, retyped)| retyped.own == Own::Pointer)
            .map(|(name, retyped)| (name.clone(), c::render(&retyped.ty, "")))
            .collect()
    }

    /// `f` run for what it finds alone: what the page says of itself stays
    /// as it was.
    pub(super) fn quietly<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let used_types = self.used_types.clone();
        let member_lookups_cut = self.member_lookups_cut;
        let caller_left_floats = self.caller_left_floats.clone();
        let extension_assumed = self.extension_assumed.get();
        let extra_arguments_dropped = self.extra_arguments_dropped;
        let unseen_folds = self.unseen_folds.borrow().clone();
        let result_enums = self.result_enums.borrow().clone();
        let found = f(self);
        self.used_types = used_types;
        self.member_lookups_cut = member_lookups_cut;
        self.caller_left_floats = caller_left_floats;
        self.extension_assumed.set(extension_assumed);
        self.extra_arguments_dropped = extra_arguments_dropped;
        self.unseen_folds.replace(unseen_folds);
        self.result_enums.replace(result_enums);
        found
    }

    /// The places the types name on `line`, and the arguments of its calls
    /// that a prototype gives an enum.
    pub(super) fn places_of(&mut self, line: &SourceLine) -> (Vec<Place>, Vec<EnumArgument>) {
        self.quietly(|this| {
            this.line(line, &mut Vec::new());
            this.bools.take();
            (this.places.take(), this.enum_arguments.take())
        })
    }

    /// The bytes of the `float` or `double` `ty` is.
    pub(super) fn number(&self, ty: &Ty) -> Option<u64> {
        match self.strip(ty) {
            Ty::Base {
                encoding: Encoding::Float,
                size: size @ (4 | 8),
                ..
            } => Some(size.into()),
            _ => None,
        }
    }

    /// The `float` and `double` members of the stack objects of `function`
    /// that the readable view declares, and those that are an enum, where the
    /// text moves bits of the frame.
    pub(super) fn read_frame(&mut self, function: &[SourceLine], solved: &flow::Solved) {
        let moved = function.iter().any(|line| {
            (FRAME_BITS.iter()).any(|(bits, _, _)| line.text.contains(&format!("{bits}rsp - ")))
        });
        if !moved {
            return;
        }
        let objects = self.quietly(|this| this.stack_types(function, solved));
        for (start, object) in &objects {
            for (at, scalar) in &object.scalars {
                let shared =
                    (object.shared.iter()).any(|&(from, to)| from < at + scalar.bytes && *at < to);
                if shared || scalar.qualified || object.fixed {
                    continue;
                }
                // An enum without a name has none to compare.
                if scalar.enumeration && scalar.bytes == 4 && !scalar.spelled.contains(['<', '(']) {
                    self.frame_enums.insert(start + at, scalar.spelled.clone());
                    continue;
                }
                let bytes = match scalar.spelled.as_str() {
                    "float" => 4,
                    "double" => 8,
                    _ => continue,
                };
                self.frame_numbers.insert(start + at, bytes);
            }
        }
    }

    /// `places`, and those of the frame in `code` that are a `float` or
    /// `double` member of a stack object ([`Context::read_frame`]).
    fn with_frame(&self, code: &str, mut places: Vec<Place>) -> Vec<Place> {
        if self.frame_numbers.is_empty() {
            return places;
        }
        for ((bits, float, size), member) in FRAME_BITS.iter().zip(FRAME_NUMBER) {
            for (start, _) in code.match_indices(bits) {
                let open = start + bits.len();
                let Some(close) = code[open..].find(')').map(|at| open + at) else {
                    continue;
                };
                let end = close + 1;
                let known = (code[open..close].strip_prefix("rsp - "))
                    .and_then(|_| stack::stack_address(&code[open..close]))
                    .is_some_and(|at| self.frame_numbers.get(&at) == Some(size));
                if !known
                    || places
                        .iter()
                        .any(|place| place.start < end && start < place.end)
                {
                    continue;
                }
                places.push(Place {
                    start,
                    end,
                    member: format!("{member}{}", &code[open..end]),
                    ty: Ty::Base {
                        name: (*float).to_owned(),
                        encoding: Encoding::Float,
                        size: *size as u32,
                    },
                    read: Read::Integer { signed: false },
                    bytes: *size,
                });
            }
        }
        places
    }

    /// Shows an enum loaded and stored in a member of a stack object of that
    /// enum as such ([`Context::read_frame`]): C++ converts no integer to it.
    /// One a variable holds is `stack_types::bare_stores`'s.
    fn stored_enum(&self, code: &str, text: &str, places: &[Place], edits: &mut Vec<LineEdit>) {
        if self.frame_enums.is_empty() {
            return;
        }
        for step in moves(code) {
            let (start, end) = step.place;
            let Some(address) = (code[start..end].strip_prefix("*(uint32_t*)("))
                .and_then(|address| address.strip_suffix(')'))
                .filter(|address| address.starts_with("rsp - "))
            else {
                continue;
            };
            let Some(spelled) =
                stack::stack_address(address).and_then(|at| self.frame_enums.get(&at))
            else {
                continue;
            };
            let (from, to) = step.value;
            let Some(place) = places.iter().find(|place| {
                place.start == from
                    && blank(code, place.end, to)
                    && place.bytes == 4
                    && matches!(place.read, Read::Integer { .. })
                    && !is_identifier(code[from..to].trim())
                    && self.enum_of_type(&place.ty).is_some()
                    && c::render(&self.strip(&place.ty), "").trim() == spelled
            }) else {
                continue;
            };
            let shown = format!("*({spelled}*)({address})");
            if replace(edits, text, start, end, shown, "field") {
                replace(edits, text, from, to, place.member.clone(), "field");
            }
        }
    }

    /// The `float` or `double` place the text at `start..end` moves the bits
    /// of.
    fn number_place<'p>(
        &self,
        places: &'p [Place],
        code: &str,
        (start, end): (usize, usize),
    ) -> Option<(&'p Place, u64)> {
        let place = places.iter().find(|place| {
            place.start == start
                && place.end <= end
                && blank(code, place.end, end)
                && matches!(place.read, Read::Integer { .. })
                // A variable, a frame slot or a global alone is declared by
                // the text itself, as an integer.
                && (place.member.contains('.') || place.member.contains("->")
                    || place.member.starts_with(FRAME_NUMBER[0])
                    || place.member.starts_with(FRAME_NUMBER[1]))
        })?;
        let size = self.number(&place.ty)?;
        (size == place.bytes).then_some((place, size))
    }

    /// Decides which of the function's own variables are declared with the
    /// type of the value they hold. All of the function's text decides, not
    /// the page's: every page declares and reads a variable alike.
    pub(super) fn plan_locals(
        &mut self,
        function: &[SourceLine],
        body: &flow::Body,
        held: Option<&str>,
    ) {
        if self.vars.is_empty() && self.globals.is_empty() {
            return;
        }
        let Some((codes, uses)) = uses(function, store::argument_registers(&self.abi)) else {
            return;
        };
        let mut plan: HashMap<String, Retyped> = HashMap::new();
        let entry = function
            .iter()
            .position(|line| own_header(line, self.entry));
        for (name, uses) in &uses {
            let param = self.carried_param(name);
            if held == Some(name)
                || uses.declared != usize::from(!param)
                || !param && self.display(name) != *name && !self.vars.contains_key(name)
            {
                continue;
            }
            if body
                .vars
                .get(name)
                .is_some_and(|evidence| evidence.mixed || evidence.param.is_some() != param)
            {
                continue;
            }
            // The routines after the function (landing pads) name the
            // register, not the parameter.
            if param {
                let end = entry.and_then(|entry| {
                    let after = codes[entry..].iter().position(|code| code == "}")?;
                    Some((entry, entry + after))
                });
                if !end.is_some_and(|(entry, end)| {
                    uses.moves.is_empty()
                        && uses
                            .others
                            .iter()
                            .all(|(line, ..)| (entry..end).contains(line))
                }) {
                    continue;
                }
            }
            if let Some(var) = self.vars.get(name) {
                let Ty::Pointer { to, size, .. } = self.strip(&var.ty) else {
                    continue;
                };
                let wide = match self.decls.get(name).and_then(|decl| decl.declared.as_ref()) {
                    Some(fields::Declared::Integer(spelled)) => spelled == "uint64_t",
                    Some(_) => true,
                    None => false,
                };
                let ty = Ty::Pointer {
                    to,
                    size,
                    reference: false,
                };
                // A pointer to numbers that other numbers are read through
                // was converted: what it points to is not what the text
                // reads.
                let number = match self.strip(&ty) {
                    Ty::Pointer { to, .. } if !flow::Stated::travels(self, &ty) => {
                        let element = self.decls.get(name).and_then(|decl| decl.declared.clone());
                        let element = match element {
                            Some(fields::Declared::Pointer { bytes, .. }) => bytes,
                            Some(fields::Declared::Struct(_)) => 0,
                            _ => 8,
                        };
                        let size = self.size_of(&to);
                        !param
                            && uses.others.iter().any(|&(line, start, end)| {
                                read_through(&codes[line], start, end, element)
                                    .is_some_and(|bytes| Some(bytes) != size)
                            })
                    }
                    _ => false,
                };
                if wide
                    && !number
                    && self.abi.pointer_size == 8
                    && (flow::Stated::to_function(self, &ty) || before_name(&c::render(&ty, "")))
                    && uses
                        .others
                        .iter()
                        .filter(|(line, ..)| !param || Some(*line) != entry)
                        .all(|&(line, start, end)| {
                            pointer_reads(&codes[line], start, end)
                                || self.null_choice(&codes[line], start, end).is_some()
                                || !param
                                    && null_moves(&codes[line])
                                        .iter()
                                        .any(|step| step.place == (start, end))
                        })
                {
                    plan.insert(
                        name.clone(),
                        Retyped {
                            ty,
                            own: Own::Pointer,
                        },
                    );
                }
                continue;
            }
            // One value, from a place of the variable's own width.
            let [(line, step)] = uses.moves.as_slice() else {
                continue;
            };
            let spelled = self.spellings.get(name).cloned().unwrap_or_default();
            if let Some(ty) = self.parked_integer(name, &spelled) {
                plan.insert(
                    name.clone(),
                    Retyped {
                        ty,
                        own: Own::Enum(spelled),
                    },
                );
                continue;
            }
            if spelled == "uint128_t"
                && step.declares
                && codes[*line][step.value.0..step.value.1].trim() == XMM0
            {
                if !self.whole_results.contains(name)
                    && let Some(ty) = self.result_number(function, &codes, uses)
                {
                    let size = self.number(&ty).unwrap_or_default();
                    plan.insert(
                        name.clone(),
                        Retyped {
                            ty,
                            own: Own::Float(size),
                        },
                    );
                }
                continue;
            }
            let Some(bytes) =
                cast_size(&spelled).filter(|_| spelled.starts_with("uint") || spelled == "int32_t")
            else {
                continue;
            };
            let (places, _) = self.places_of(&function[*line]);
            let places = self.with_frame(&codes[*line], places);
            let Some(place) = places.iter().find(|place| {
                place.start == step.value.0
                    && place.end <= step.value.1
                    && codes[*line][place.end..step.value.1].trim().is_empty()
                    && place.bytes == bytes
                    && matches!(place.read, Read::Integer { .. })
            }) else {
                continue;
            };
            let taken = uses.others.iter().any(|&(line, start, end)| {
                codes[line][..start].ends_with('&') && !codes[line][..start].ends_with("&&")
                    || pointer_use(&codes[line], start, end) == Some(PointerUse::Updated)
            });
            if taken {
                continue;
            }
            if self.number(&place.ty) == Some(bytes) && spelled != "int32_t" {
                // Only what `own_types` reads as the number.
                let Some((_, size)) = self.number_place(&places, &codes[*line], step.value) else {
                    continue;
                };
                let from_bits = if size == 4 {
                    "__float_from_bits("
                } else {
                    "__double_from_bits("
                };
                let ty = self.strip(&place.ty);
                let mut numbers = 0;
                for &(line, start, end) in &uses.others {
                    let code = &codes[line];
                    if code[..start].ends_with(from_bits) && code[end..].starts_with(')') {
                        numbers += 1;
                    } else if let Some(step) =
                        moves(code).iter().find(|step| step.value == (start, end))
                    {
                        let (places, _) = self.places_of(&function[line]);
                        let places = self.with_frame(code, places);
                        numbers += usize::from(
                            self.number_place(&places, code, step.place)
                                .is_some_and(|(_, bytes)| bytes == size)
                                || self
                                    .float_element(code, step.place)
                                    .is_some_and(|(_, bytes)| bytes == size),
                        );
                    }
                }
                // Mostly read as an integer: it stays one.
                if numbers > 0 && numbers * 2 >= uses.others.len() {
                    plan.insert(
                        name.clone(),
                        Retyped {
                            ty,
                            own: Own::Float(size),
                        },
                    );
                }
            } else if self.enum_of_type(&place.ty).is_some()
                && self.size_of(&place.ty) == Some(bytes)
            {
                plan.insert(
                    name.clone(),
                    Retyped {
                        ty: self.strip(&place.ty),
                        own: Own::Enum(spelled),
                    },
                );
            }
        }
        self.plan_globals(&codes, &mut plan);
        for (name, retyped) in &plan {
            if matches!(retyped.own, Own::Enum(_)) || self.global_names.contains_key(name) {
                self.vars.insert(
                    name.clone(),
                    Var {
                        name: self
                            .global_names
                            .get(name)
                            .and_then(|address| self.global_pointer(*address))
                            .map(|(name, _)| name),
                        ty: retyped.ty.clone(),
                        source: PROPAGATED.to_owned(),
                    },
                );
            }
        }
        self.retyped = plan;
    }

    /// The `float` or `double` a variable that takes the XMM0 a call left is,
    /// by its `uses`: all of them read just the bits of that number, and one
    /// says which it is. It stores them in a place of the type, hands them to
    /// a parameter of the type, or reads the low lane.
    fn result_number(
        &mut self,
        function: &[SourceLine],
        codes: &[String],
        uses: &Uses,
    ) -> Option<Ty> {
        let mut number: Option<Ty> = None;
        let mut bits = Vec::new();
        for &(line, start, end) in &uses.others {
            let code = &codes[line];
            let (before, after) = (&code[..start], &code[end..]);
            let read = if let Some(step) = moves(code).iter().find(|step| {
                (step.value.0..step.value.1).contains(&start)
                    && code[step.value.0..step.value.1].trim() == &code[start..end]
            }) {
                let (places, _) = self.places_of(&function[line]);
                let places = self.with_frame(code, places);
                match self.number_place(&places, code, step.place) {
                    Some((place, _)) => self.strip(&place.ty),
                    None => {
                        let target = &code[step.place.0..step.place.1];
                        let size = [("*(uint32_t*)", 4), ("*(uint64_t*)", 8)]
                            .into_iter()
                            .find_map(|(cast, size)| target.starts_with(cast).then_some(size));
                        bits.push(size?);
                        continue;
                    }
                }
            } else if let Some((_, _, size)) = LANES
                .iter()
                .find(|(open, close, _)| before.ends_with(open) && after.starts_with(close))
            {
                scalar(*size)
            } else if before.ends_with("(uint32_t)") {
                bits.push(4);
                continue;
            } else if before.ends_with("(uint64_t)") {
                bits.push(8);
                continue;
            } else {
                self.number_taken(&function[line], code, (start, end))?
            };
            let size = self.number(&read)?;
            if *number.get_or_insert(read) != scalar(size) {
                return None;
            }
        }
        let size = self.number(number.as_ref()?)?;
        (bits.iter().all(|&bits| bits == size)).then_some(scalar(size))
    }

    /// The `float` or `double` the prototype of the function called on `line`
    /// declares the parameter with that the argument `/*xmm1*/ v2`, whose
    /// value is `start..end`, arrives as.
    fn number_taken(
        &self,
        line: &SourceLine,
        code: &str,
        (start, end): (usize, usize),
    ) -> Option<Ty> {
        let (from, register) = xmm_note(&line.text, start)?;
        if !code[..from].trim_end().ends_with(['(', ','])
            || !code[end..].trim_start().starts_with([',', ')'])
        {
            return None;
        }
        // The innermost call around it.
        let callee = (line.tokens.iter())
            .filter_map(|token| Some((called(token)?, token)))
            .filter(|(_, token)| {
                let after = token.start as usize + usize::from(token.len);
                super::call_arguments(&line.text, after).is_some_and(|spans| {
                    spans.iter().any(|&(first, last)| {
                        first <= from
                            && end <= last
                            && line.text[first..last].trim() == &line.text[from..end]
                    })
                })
            })
            .map(|(callee, _)| callee)
            .next()?;
        if self.folded(callee) {
            return None;
        }
        let signature = self.callee_signature(callee)?;
        let received = self.parameter_registers(&signature);
        let &(_, index) = received.iter().find(|(name, _)| *name == register)?;
        let ty = self.strip(&signature.params.get(index)?.1);
        self.number(&ty).map(scalar)
    }

    /// Whether `ident` is a parameter the stored header declares and that has
    /// a type of its own: one no prototype types, whose type is a variable's
    /// or carried from the calls it goes to, or one of the prototype where
    /// the stored header stays (`T::f(struct s_1000_1 *this, uint64_t n)`).
    /// Such a prototype does not fit the code in full: one another tool
    /// exported, or of one of several functions folded to this code, says
    /// nothing of the parameter then.
    pub(super) fn carried_param(&self, ident: &str) -> bool {
        if self.typed_params.contains(&ident) {
            return self.header == Header::Stored && {
                let (folded, imported) = self.doubted_signature();
                !folded && !imported
            };
        }
        self.typed_params.is_empty() && self.untyped_param(ident)
    }

    /// Whether `ident` is a parameter's register the header shown gives the
    /// stored type.
    pub(super) fn untyped_param(&self, ident: &str) -> bool {
        !self.typed_params.contains(&ident) && store::argument_registers(&self.abi).contains(&ident)
    }

    /// The edits that declare the parameters of the stored header with the
    /// types [`Self::plan_locals`] gives them.
    pub(super) fn carried_params(&mut self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        if !own_header(line, self.entry) {
            return;
        }
        for token in &line.tokens {
            let start = token.start as usize;
            let end = start + usize::from(token.len);
            let Some(name) = line.text.get(start..end) else {
                continue;
            };
            let Some(retyped) = self.retyped.get(name) else {
                continue;
            };
            if token.kind != TokenKind::Param || !self.carried_param(name) {
                continue;
            }
            let ty = retyped.ty.clone();
            let before = &line.text[..start];
            let Some(open) = before.rfind(['(', ',']) else {
                continue;
            };
            let from = start - before[open + 1..].trim_start().len();
            let shown = c::render(&ty, &self.display(name));
            self.note_type(&ty);
            replace(edits, &line.text, from, end, shown, "variable");
        }
    }

    /// The globals the text declares `extern uint64_t g;` that the set
    /// types as pointers to structures, where every use of them reads the
    /// same from a pointer.
    fn plan_globals(&self, codes: &[String], plan: &mut HashMap<String, Retyped>) {
        if self.abi.pointer_size != 8 {
            return;
        }
        for (name, address) in &self.global_names {
            let Some((_, ty)) = self.pointer_global(name) else {
                continue;
            };
            // A symbol's name is kept; `g_<address>` goes by the set's.
            let other = !name.starts_with("g_")
                && self
                    .set
                    .global_name(*address)
                    .is_some_and(|other| other != name);
            if other
                || self.vars.contains_key(name)
                || self.decls.contains_key(name)
                || c::render(&ty, "").contains(['(', '['])
            {
                continue;
            }
            let reads = codes.iter().all(|code| {
                if code.trim_start().starts_with("extern ") || !code.contains(name.as_str()) {
                    return true;
                }
                let steps = moves(code);
                code.match_indices(name.as_str()).all(|(start, _)| {
                    let end = start + name.len();
                    code[..start].bytes().last().is_some_and(word)
                        || code[end..].bytes().next().is_some_and(word)
                        || steps.iter().any(|step| step.place == (start, end))
                        || pointer_reads(code, start, end)
                })
            });
            if reads {
                plan.insert(
                    name.clone(),
                    Retyped {
                        ty,
                        own: Own::Pointer,
                    },
                );
            }
        }
    }

    /// The edits that declare the variables of [`Self::plan_locals`] with
    /// their types, convert what is assigned to them, and show the moves of
    /// `float` and `double` places as moves of numbers.
    pub(super) fn own_types(&mut self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        let text = line.text.as_str();
        let places = self.places.borrow().clone();
        let Some(code) = operand::code(text) else {
            return;
        };
        let places = self.with_frame(&code, places);
        self.stored_floats(&code, text, edits);
        self.copied_pointers(&code, &places, edits);
        self.stored_enum(&code, text, &places, edits);
        let named = !self.retyped.is_empty()
            && (values(&code)
                .iter()
                .any(|&(start, end)| self.retyped.contains_key(&code[start..end]))
                || line.tokens.iter().any(|token| {
                    token.kind == TokenKind::Global
                        && code
                            .get(
                                token.start as usize..token.start as usize + usize::from(token.len),
                            )
                            .is_some_and(|name| self.retyped.contains_key(name))
                }));
        let replaced = || {
            !self.replaced.is_empty()
                && (moves(&code).iter())
                    .any(|step| (self.replaced).contains_key(&code[step.place.0..step.place.1]))
        };
        if places.is_empty() && !named && !code.contains('[') && !replaced() {
            return;
        }
        let steps = moves(&code);
        // A move between places of one floating-point type.
        let mut settled: Vec<(usize, usize)> = Vec::new();
        for step in &steps {
            let target = &code[step.place.0..step.place.1];
            let size = match self.retyped.get(target) {
                Some(Retyped {
                    own: Own::Float(size),
                    ..
                }) => *size,
                Some(_) => continue,
                None => match self.number_place(&places, &code, step.place) {
                    // Other passes show a constant stored in a global or
                    // the frame.
                    Some((place, _))
                        if !place.member.contains("->")
                            && literal_value(code[step.value.0..step.value.1].trim()).is_some() =>
                    {
                        continue;
                    }
                    Some((_, size)) => size,
                    None => match self.float_element(&code, step.place) {
                        Some((_, size)) => size,
                        None => continue,
                    },
                },
            };
            let (from, to) = step.value;
            let Some(value) = self.number_value(&places, &code, text, step.value, size, edits)
            else {
                if code[from..to].trim() == XMM0 && self.retyped.contains_key(target) {
                    let lane = if size == 4 {
                        "_mm_cvtss_f32((__m128)__result_xmm0())"
                    } else {
                        "_mm_cvtsd_f64((__m128d)__result_xmm0())"
                    };
                    replace(edits, text, from, to, lane.to_owned(), "variable");
                    continue;
                }
                // C would convert the integer of the bits to the number.
                if self.retyped.contains_key(target) {
                    let bits = if size == 4 {
                        "__float_from_bits("
                    } else {
                        "__double_from_bits("
                    };
                    for (at, text) in [(from, bits), (to, ")")] {
                        edits.push(LineEdit {
                            start: at,
                            end: at,
                            text: text.to_owned(),
                            kind: "variable",
                            was: String::new(),
                        });
                    }
                    edits.sort_by_key(|edit| (edit.start, edit.end));
                }
                continue;
            };
            if let Some((place, _)) = self.number_place(&places, &code, step.place) {
                let (start, end, member) = (place.start, place.end, place.member.clone());
                if !replace(edits, text, start, end, member, "field") {
                    continue;
                }
            }
            if let Some((end, _)) = self.float_element(&code, step.place) {
                let start = step.place.0;
                let name = self.display(&code[start..end]);
                if !replace(edits, text, start, end, name, "parameter") {
                    continue;
                }
            }
            replace(edits, text, from, to, value, "field");
            settled.push((from, to));
        }
        // `__float_from_bits(<the bits of a float place>)` is the place, and
        // a variable that is a number now is read as one.
        for (open, size) in [("__float_from_bits(", 4), ("__double_from_bits(", 8)] {
            for (at, _) in code.match_indices(open) {
                let start = at + open.len();
                if let Ok(Some((_, close))) = operand::enclosing(&code, start, start)
                    && let Some((end, bytes)) = self.float_element(&code, (start, close))
                    && bytes == size
                {
                    let name = self.display(&code[start..end]);
                    if replace(edits, text, start, end, name, "parameter") {
                        replace(edits, text, at, start, String::new(), "field");
                        replace(edits, text, close, close + 1, String::new(), "field");
                    }
                    continue;
                }
                let Some(place) = places.iter().find(|place| {
                    place.start == start
                        && code[place.end..].trim_start().starts_with(')')
                        && self
                            .number_place(&places, &code, (place.start, place.end))
                            .is_some_and(|(_, bytes)| bytes == size)
                }) else {
                    continue;
                };
                let end = place.end + code[place.end..].find(')').unwrap_or(0) + 1;
                replace(edits, text, at, end, place.member.clone(), "field");
            }
        }
        for (start, end) in values(&code) {
            let Some(Retyped {
                own: Own::Float(size),
                ..
            }) = self.retyped.get(&code[start..end])
            else {
                continue;
            };
            if settled.iter().any(|&(from, to)| from <= start && end <= to)
                || steps.iter().any(|step| step.place == (start, end))
                || declaration(&code).is_some_and(|first| declared(&code, first).is_some())
                    && steps.is_empty()
            {
                continue;
            }
            let (from_bits, bits) = if *size == 4 {
                (FROM_BITS[0], "__float_bits")
            } else {
                (FROM_BITS[1], "__double_bits")
            };
            let name = code[start..end].to_owned();
            if let Some((open, close, _)) = LANES.iter().find(|(open, close, _)| {
                code[..start].ends_with(open) && code[end..].starts_with(close)
            }) {
                let (from, to) = (start - open.len(), end + close.len());
                replace(edits, text, from, to, name, "variable");
            } else if let Some((from, _)) = xmm_note(text, start) {
                let note = if *size == 4 {
                    "/*float*/"
                } else {
                    "/*double*/"
                };
                let shown = format!("{note} {name}");
                replace(edits, text, from, end, shown, "variable");
            } else if code[..start].ends_with(from_bits) && code[end..].starts_with(')') {
                replace(
                    edits,
                    text,
                    start - from_bits.len(),
                    end + 1,
                    name,
                    "variable",
                );
            } else if let Some(from) = converted(edits, &code, (start, end), from_bits) {
                replace(edits, text, from, end, name, "variable");
            } else {
                let shown = format!("{bits}({name})");
                replace(edits, text, start, end, shown, "variable");
            }
        }
        // What a pointer is given in a condition.
        let mut given = steps.clone();
        given.extend(null_moves(&code).into_iter().filter(|step| {
            self.retyped
                .get(&code[step.place.0..step.place.1])
                .is_some_and(|retyped| retyped.own == Own::Pointer)
        }));
        // An enum loaded into a variable of it needs no conversion.
        for step in &given {
            if let Some(Retyped {
                own: own @ (Own::Enum(_) | Own::Pointer),
                ty,
            }) = self.retyped.get(&code[step.place.0..step.place.1])
                && let Some(place) = places.iter().find(|place| {
                    place.start == step.value.0 && blank(&code, place.end, step.value.1)
                })
                && (!matches!(own, Own::Pointer) || flow::Stated::same(self, &place.ty, ty))
            {
                let (start, end, member) = (place.start, place.end, place.member.clone());
                replace(edits, text, start, end, member, "field");
            }
        }
        // A pointer stored in a pointer of its type.
        for step in &steps {
            if let Some(place) = places
                .iter()
                .find(|place| place.start == step.place.0 && blank(&code, place.end, step.place.1))
            {
                self.plain_pointer(line, &code, step.value, &places, &place.ty, edits);
            }
        }
        self.assigned_pointer(line, &code, &given, &places, edits);
        self.chosen_pointers(text, &code, edits);
        self.declare(text, &code, &steps, edits);
    }

    /// Converts a pointer the text now declares as one to a structure where
    /// it is copied to a variable that stays the pointer to a number the
    /// stored text declares: `v2 = (uint32_t *)v1;` for a `struct E *v1` or a
    /// `const char *v1`, and any pointer copied to one that points to an
    /// inferred structure. The
    /// pointer is a variable or a member (`v2 = (uint32_t *)p->next;`). C++
    /// has no such copy without it, and the address is the same.
    fn copied_pointers(&self, code: &str, places: &[Place], edits: &mut Vec<LineEdit>) {
        for step in moves(code) {
            let target = &code[step.place.0..step.place.1];
            let (from, to) = step.value;
            let value = code[from..to].trim();
            let Some(declared @ (fields::Declared::Pointer { .. } | fields::Declared::Struct(_))) =
                (self.decls.get(target)).and_then(|decl| decl.declared.as_ref())
            else {
                continue;
            };
            let to = from + code[from..to].trim_end().len();
            let start = to - value.len();
            // A member the types name in place of what the code reads. The
            // address of a table stays as it is.
            let member = places.iter().find(|place| {
                (place.start, place.end) == (start, to)
                    && place.bytes == 8
                    && !place.member.ends_with(virtuals::TABLE)
                    && !place.member.starts_with(['&', '*', '('])
            });
            if matches!(declared, fields::Declared::Pointer { element, .. } if element == "void")
                || self.retyped.contains_key(target)
                || self.replaced.contains_key(target)
                || member.is_none() && !self.own_declaration(value)
            {
                continue;
            }
            let own = match member {
                Some(place) => Some(self.strip(&place.ty)),
                None => self.vars.get(value).map(|var| self.strip(&var.ty)),
            };
            let Some(Ty::Pointer { to: pointee, .. }) = &own else {
                continue;
            };
            let other = match declared {
                fields::Declared::Struct(_) => {
                    own.as_ref().is_some_and(|own| self.points_to_value(own))
                }
                fields::Declared::Pointer { element, .. } => !self.is_element(pointee, element),
                fields::Declared::Integer(_) => false,
            };
            if !other {
                continue;
            }
            let spelled = format!("({})", declared.spelled().replace("* *", "**"));
            if let Some(place) = member {
                if let Some(edit) = (edits.iter_mut())
                    .find(|edit| (edit.start, edit.end) == (start, to) && edit.text == place.member)
                {
                    edit.text.insert_str(0, &spelled);
                }
                continue;
            }
            // One that is converted already.
            if (edits.iter()).any(|edit| {
                edit.start == start && (edit.end == start || edit.text.starts_with(['(', '&']))
            }) {
                continue;
            }
            let cast = LineEdit {
                start,
                end: start,
                text: spelled,
                kind: "variable",
                was: String::new(),
            };
            surround(edits, vec![cast]);
            edits.sort_by_key(|edit| (edit.start, edit.end));
        }
    }

    /// The other arm of the conditional the variable `start..end` of `code` is
    /// one arm of, `v1 != 0 ? v1 : (uint64_t)&g_5000`, where that arm is null,
    /// the address of a constant or a string and nothing is computed with what the
    /// conditional gives: it is an argument of a call, returned, or the value
    /// of a variable or place of the pointer's width. With both arms pointers
    /// it is the same value.
    fn null_choice(&self, code: &str, start: usize, end: usize) -> Option<(usize, usize)> {
        let (mut from, mut to, argument) = segment(code, (start, end))?;
        let mut whole = argument;
        if !argument {
            let step = moves(code)
                .into_iter()
                .find(|step| step.value.0 <= from && to <= step.value.1);
            if let Some(step) = step {
                let place = &code[step.place.0..step.place.1];
                whole = place.starts_with("*(uint64_t*)")
                    || (self.decls.get(place)).is_some_and(|decl| match &decl.declared {
                        Some(fields::Declared::Integer(spelled)) => spelled == "uint64_t",
                        Some(_) => true,
                        None => false,
                    });
                (from, to) = step.value;
            } else {
                let keyword = return_keyword(code)?;
                from = keyword + "return".len();
                to = code.trim_end().strip_suffix(';')?.len();
                whole = from <= start && end <= to;
            }
        }
        // Parentheses around all of it.
        let trimmed = |(from, to): (usize, usize)| {
            let part = &code[from..to];
            let from = from + part.len() - part.trim_start().len();
            (from, from + part.trim().len())
        };
        (from, to) = trimmed((from, to));
        while code[from..to].starts_with('(')
            && let Ok(Some((_, close))) = operand::enclosing(code, from + 1, from + 1)
            && close + 1 == to
        {
            (from, to) = trimmed((from + 1, to - 1));
        }
        let operators = operand::operators(code, from, to);
        let choice: Vec<_> = (operators.iter())
            .filter(|operator| matches!(operator.text, "?" | ":"))
            .collect();
        let [question, colon] = choice.as_slice() else {
            return None;
        };
        if !whole
            || question.text != "?"
            || colon.text != ":"
            || operators
                .iter()
                .any(|operator| operator.precedence() == operand::ASSIGN)
        {
            return None;
        }
        let arms = [
            trimmed((question.end(), colon.at)),
            trimmed((colon.end(), to)),
        ];
        let other = match arms {
            [first, second] if first == (start, end) => second,
            [first, second] if second == (start, end) => first,
            _ => return None,
        };
        let value = &code[other.0..other.1];
        (value == "0" || operand::constant_address(value)).then_some(other)
    }

    /// Converts the constant arm of [`Self::null_choice`] to the type of the
    /// variable that is the other.
    fn chosen_pointers(&self, text: &str, code: &str, edits: &mut Vec<LineEdit>) {
        const CAST: &str = "(uint64_t)";
        if !code.contains(" ? ") {
            return;
        }
        for (start, end) in values(code) {
            if let Some(Retyped {
                own: Own::Pointer,
                ty,
            }) = self.retyped.get(&code[start..end])
                && let Some((from, to)) = self.null_choice(code, start, end)
                && &code[from..to] != "0"
            {
                let literal = code[..to].ends_with('"');
                // A literal is a `char *` as it stands.
                let cast = match literal && self.points_to_char(ty) {
                    true => String::new(),
                    false => format!("({})", c::render(ty, "")),
                };
                if code[from..to].starts_with(CAST) {
                    replace(edits, text, from, from + CAST.len(), cast, "variable");
                } else if !cast.is_empty() {
                    let added = LineEdit {
                        start: from,
                        end: from,
                        text: cast,
                        kind: "variable",
                        was: String::new(),
                    };
                    surround(edits, vec![added]);
                    edits.sort_by_key(|edit| (edit.start, edit.end));
                }
            }
        }
    }

    /// The bytes of the `float` or `double` element `from..to` of `code`
    /// is (`p[i]` of a `float *p` the text declares `uint32_t *p`), and
    /// where the pointer's name ends.
    fn float_element(&self, code: &str, (from, to): (usize, usize)) -> Option<(usize, u64)> {
        let name = &code[from..from + code[from..to].bytes().take_while(|b| word(*b)).count()];
        let end = from + name.len();
        if !self.own_declaration(name) || !code[end..to].starts_with('[') {
            return None;
        }
        let (_, close) = operand::enclosing(code, end + 1, end + 1).ok()??;
        let Ty::Pointer { to: element, .. } = self.strip(&self.vars.get(name)?.ty) else {
            return None;
        };
        let size = self.number(&element)?;
        let fields::Declared::Pointer { bytes, .. } = self.decls.get(name)?.declared.as_ref()?
        else {
            return None;
        };
        (*bytes == size && blank(code, close + 1, to)).then_some((end, size))
    }

    /// The bytes of the `float` or `double` parameter `value` is the
    /// register of. None where the stored text declares it as the number of
    /// the other width ([`Self::float_use`]).
    fn float_register(&self, value: &str) -> Option<u64> {
        let whole = value.starts_with("xmm")
            && self.typed_params.contains(&value)
            && (self.stored_params.contains_key(value)
                || self.caller_left_floats.contains_key(value));
        let size = self.number(&self.vars.get(value).filter(|_| whole)?.ty)?;
        let other = match self.stored_params.get(value).map(String::as_str) {
            Some("float") => size != 4,
            Some("double") => size != 8,
            _ => false,
        };
        (!other).then_some(size)
    }

    /// Shows the register of a `float` or `double` parameter stored in a
    /// place of its width (`*(uint32_t*)(rcx + 8) = xmm1;`) as the bits of
    /// the parameter: C cuts the register off to them.
    fn stored_floats(&self, code: &str, text: &str, edits: &mut Vec<LineEdit>) {
        for step in moves(code) {
            let (from, to) = step.value;
            let value = code[from..to].trim();
            let place = &code[step.place.0..step.place.1];
            // The low lane cut off, moved as it is.
            if let Some((register, spelled, size)) = low_lane_of(value)
                && self.float_register(register) == Some(size)
                && let Some(rest) = place
                    .strip_prefix("*(")
                    .and_then(|rest| rest.strip_prefix(spelled))
                && rest.starts_with("*)")
            {
                let at = step.place.0 + "*(".len();
                let float = if size == 4 { "float" } else { "double" };
                // Both or neither: bits kept as a number are another number.
                let mut both = edits.clone();
                let shown = self.display(register);
                if replace(
                    &mut both,
                    text,
                    at,
                    at + spelled.len(),
                    float.to_owned(),
                    "type",
                ) && replace(&mut both, text, from, to, shown, "parameter")
                {
                    *edits = both;
                }
                continue;
            }
            let Some(size) = self.float_register(value) else {
                continue;
            };
            let (spelled, bits) = if size == 4 {
                ("uint32_t", "__float_bits")
            } else {
                ("uint64_t", "__double_bits")
            };
            let field = place
                .rsplit_once("->")
                .and_then(|(base, field)| self.inferred(base, field))
                .is_some_and(|known| known == (size, Read::Integer { signed: false }));
            let through = place
                .strip_prefix("*(")
                .and_then(|rest| rest.strip_prefix(spelled))
                .is_some_and(|rest| rest.starts_with("*)"));
            // `v2[4]` of a `uint32_t *v2`.
            let element = place
                .split_once('[')
                .and_then(|(name, _)| Some((name, self.decls.get(name)?.declared.as_ref()?)))
                .is_some_and(|(name, decl)| {
                    !self.retyped.contains_key(name)
                        && !self.vars.contains_key(name)
                        && place.ends_with(']')
                        && place.matches('[').count() == 1
                        && decl.spelled() == format!("{spelled} *")
                });
            let declared = self.spellings.get(place).map(String::as_str) == Some(spelled)
                && !self.retyped.contains_key(place);
            if through || field || element || declared {
                let shown = format!("{bits}({})", self.display(value));
                replace(edits, text, from, to, shown, "parameter");
            }
        }
    }

    /// The number of `size` bytes whose bits `from..to` of the line are, as
    /// it is written.
    fn number_value(
        &self,
        places: &[Place],
        code: &str,
        text: &str,
        (from, to): (usize, usize),
        size: u64,
        edits: &[LineEdit],
    ) -> Option<String> {
        let value = code[from..to].trim();
        if let Some(bits) = literal_value(value) {
            return float_literal(bits, size);
        }
        if let Some((place, bytes)) = self.number_place(places, code, (from, to)) {
            return (bytes == size).then(|| place.member.clone());
        }
        if let Some(Retyped {
            own: Own::Float(bytes),
            ..
        }) = self.retyped.get(value)
        {
            return (*bytes == size).then(|| value.to_owned());
        }
        let register = low_lane_of(value)
            .filter(|(_, _, bytes)| *bytes == size)
            .map_or(value, |(register, _, _)| register);
        if self.float_register(register) == Some(size) {
            return Some(self.display(register));
        }
        if let Some((end, bytes)) = self.float_element(code, (from, to)) {
            let close = from + code[from..to].trim_end().len();
            let mut shown = self.display(&code[from..end]);
            let mut last = end;
            for edit in edits
                .iter()
                .filter(|edit| edit.start >= end && edit.end <= close)
            {
                shown.push_str(text.get(last..edit.start)?);
                shown.push_str(&edit.text);
                last = edit.end;
            }
            shown.push_str(text.get(last..close)?);
            return (bytes == size).then_some(shown);
        }
        // The bits of a parameter, or of a value computed as a number.
        let (bits, cast) = if size == 4 {
            ("__float_bits(", "((uint32_t)__float_bits(")
        } else {
            ("__double_bits(", "((uint64_t)__double_bits(")
        };
        if let Some(edit) = edits
            .iter()
            .find(|edit| edit.start == from && edit.end == from + value.len())
        {
            return edit
                .text
                .strip_prefix(cast)
                .and_then(|rest| rest.strip_suffix("))"))
                .filter(|name| is_identifier(name))
                .map(str::to_owned);
        }
        let inner = value.strip_prefix(bits)?.strip_suffix(')')?;
        let open = from + bits.len();
        operand::enclosing(code, open, open)
            .is_ok_and(|found| found.is_some_and(|(_, close)| close + 1 == from + value.len()))
            .then_some(())?;
        // An edit inside it is part of the value.
        let mut out = String::new();
        let (mut last, end) = (open, open + inner.len());
        for edit in edits
            .iter()
            .filter(|edit| edit.start >= open && edit.end <= end)
        {
            out.push_str(text.get(last..edit.start)?);
            out.push_str(&edit.text);
            last = edit.end;
        }
        out.push_str(text.get(last..end)?);
        Some(out)
    }

    /// Leaves out the conversion to an integer of `from..to` of the line,
    /// where what is converted is a pointer of the type `ty` that takes it.
    fn plain_pointer(
        &self,
        line: &SourceLine,
        code: &str,
        (from, to): (usize, usize),
        places: &[Place],
        ty: &Ty,
        edits: &mut Vec<LineEdit>,
    ) {
        const CAST: &str = "(uint64_t)";
        let from = from + code[from..to].len() - code[from..to].trim_start().len();
        let value = from + CAST.len();
        if self.abi.pointer_size == 8
            && matches!(self.strip(ty), Ty::Pointer { .. })
            && code[from..to].starts_with(CAST)
            && (self.has_type(line, code, (value, to), places, ty)
                || self.is_address_of(code, (value, to), ty, edits))
        {
            replace(edits, &line.text, from, value, String::new(), "variable");
        }
    }

    /// The same for what a function whose shown prototype returns a pointer
    /// returns.
    pub(super) fn returned_pointer(
        &self,
        line: &SourceLine,
        signature: &Signature,
        edits: &mut Vec<LineEdit>,
    ) {
        let Some(ret) = &signature.ret else {
            return;
        };
        if !matches!(self.strip(ret), Ty::Pointer { .. }) {
            return;
        }
        let Some(code) = operand::code(&line.text) else {
            return;
        };
        if let Some(keyword) = return_keyword(&code)
            && let Some(semi) = code.trim_end().strip_suffix(';').map(str::len)
            && keyword + "return".len() < semi
        {
            let places = self.places.borrow().clone();
            let value = (keyword + "return".len(), semi);
            self.plain_pointer(line, &code, value, &places, ret, edits);
        }
    }

    /// Converts what a variable declared as a pointer is given, where C does
    /// not already have it as a pointer of that type.
    fn assigned_pointer(
        &self,
        line: &SourceLine,
        code: &str,
        steps: &[Move],
        places: &[Place],
        edits: &mut Vec<LineEdit>,
    ) {
        let text = line.text.as_str();
        for step in steps {
            let name = &code[step.place.0..step.place.1];
            let ty = match self.retyped.get(name) {
                Some(Retyped {
                    own: Own::Pointer,
                    ty,
                }) => ty,
                Some(_) => continue,
                None => match self.replaced.get(name) {
                    Some(ty) => ty,
                    None => continue,
                },
            };
            let (mut from, to) = step.value;
            let value = code[from..to].trim();
            if literal_value(value) == Some(0) || self.has_type(line, code, (from, to), places, ty)
            {
                continue;
            }
            // `v1 != 0 ? v1 : "none"`: both arms are ([`Self::chosen_pointers`]).
            if operand::null_default(value)
                .and_then(|chosen| self.retyped.get(chosen))
                .is_some_and(|chosen| {
                    matches!(chosen.own, Own::Pointer) && flow::Stated::same(self, &chosen.ty, ty)
                })
            {
                continue;
            }
            // The address of a global of that type, as an integer.
            let cast = "(uint64_t)";
            if value.starts_with(cast)
                && let at = from + code[from..to].find(cast).unwrap_or(0) + cast.len()
                && self.is_address_of(code, (at, to), ty, edits)
            {
                replace(edits, text, at - cast.len(), at, String::new(), "variable");
                continue;
            }
            // The text of a literal, or the address of one.
            if let Some(literal) = value.strip_prefix(cast)
                && self.points_to_char(ty)
                && let at = from + code[from..to].find(cast).unwrap_or(0) + cast.len()
                && let address = strings::placeholder(literal)
                && (address.is_some_and(|address| self.short_literal(address).is_some())
                    || literal.starts_with('"') && flow::Stated::to_const(self, ty))
            {
                let shown =
                    address.map_or_else(String::new, |_| format!("({})", c::render(ty, "")));
                replace(edits, text, at - cast.len(), at, shown, "variable");
                continue;
            }
            // The conversion to what the stored text declares it as.
            let mut was = 0;
            if let Some(decl) = self.decls.get(name).and_then(|decl| decl.declared.as_ref())
                && !matches!(decl, fields::Declared::Integer(_))
                && value.starts_with(&format!("({})", decl.spelled()))
                && operand::operators(code, from, to).is_empty()
            {
                was = decl.spelled().len() + 2;
            }
            let mut cast = format!("({})", c::render(ty, ""));
            if was > 0 && self.has_type(line, code, (from + was, to), places, ty) {
                cast.clear();
            }
            let compound = was == 0 && !operand::operators(code, from, to).is_empty();
            if was > 0 {
                if edits
                    .iter()
                    .any(|edit| edit.start < from + was && from < edit.end)
                {
                    continue;
                }
                let end = from + was;
                edits.push(LineEdit {
                    start: from,
                    end,
                    text: cast,
                    kind: "variable",
                    was: text[from..end].to_owned(),
                });
            } else {
                from += code[from..to].len() - code[from..to].trim_start().len();
                let end = from + value.len();
                let mut added = vec![LineEdit {
                    start: from,
                    end: from,
                    text: if compound { format!("{cast}(") } else { cast },
                    kind: "variable",
                    was: String::new(),
                }];
                if compound {
                    added.push(LineEdit {
                        start: end,
                        end,
                        text: ")".to_owned(),
                        kind: "variable",
                        was: String::new(),
                    });
                }
                surround(edits, added);
            }
            edits.sort_by_key(|edit| (edit.start, edit.end));
        }
    }

    /// Whether the value `from..to` of the line is `&g`, shown as the address
    /// of a global of the type `ty` points to, and of nothing else.
    fn is_address_of(
        &self,
        code: &str,
        (from, to): (usize, usize),
        ty: &Ty,
        edits: &[LineEdit],
    ) -> bool {
        let value = code[from..to].trim();
        let Some(address) = value
            .strip_prefix("&g_")
            .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        else {
            return false;
        };
        let Ty::Pointer { to: pointee, .. } = self.strip(ty) else {
            return false;
        };
        let (Some(global), Some(label)) = (self.globals.get(&address), self.global_label(address))
        else {
            return false;
        };
        let first = match self.strip(&global.ty) {
            Ty::Array { of, .. } => Some(*of),
            _ => None,
        };
        let shown = format!("&{label}{}", if first.is_some() { "[0]" } else { "" });
        let ty = first.as_ref().unwrap_or(&global.ty);
        // Not where the text says that it may be the end of another object.
        edits
            .iter()
            .any(|edit| edit.start == from && edit.was == value && edit.text == shown)
            && self.canonical(ty, 0) == self.canonical(&pointee, 0)
    }

    /// Whether C has the value `from..to` of the line as a pointer of type
    /// `ty`, as it is shown.
    fn has_type(
        &self,
        line: &SourceLine,
        code: &str,
        (from, to): (usize, usize),
        places: &[Place],
        ty: &Ty,
    ) -> bool {
        let value = code[from..to].trim();
        if self.own_declaration(value) {
            return self
                .vars
                .get(value)
                .is_some_and(|var| flow::Stated::same(self, &var.ty, ty))
                && (self.retyped.contains_key(value) || self.stored_params.contains_key(value));
        }
        if let Some(place) = places
            .iter()
            .find(|place| place.start == from && blank(code, place.end, to))
        {
            return flow::Stated::same(self, &place.ty, ty);
        }
        // `f(...)`, whole.
        let Some(token) = line
            .tokens
            .iter()
            .find(|token| called(token).is_some() && (from..to).contains(&(token.start as usize)))
        else {
            return false;
        };
        let start = token.start as usize;
        let end = start + usize::from(token.len);
        if !code[from..start]
            .bytes()
            .all(|b| word(b) || matches!(b, b':' | b'~'))
        {
            return false;
        }
        let whole = argument_list(&line.text, end)
            .is_some_and(|(_, close)| code[close + 1..to].trim().is_empty());
        whole
            && called(token)
                .and_then(|address| self.callee_signature(address))
                .and_then(|signature| signature.ret)
                .is_some_and(|ret| {
                    let stripped = self.strip(&ret);
                    let void = matches!(&stripped, Ty::Pointer { to, .. }
                        if matches!(self.strip(to), Ty::Void));
                    void || flow::Stated::same(self, &ret, ty)
                })
    }

    /// The edit that declares the variables of the line with their types.
    fn declare(&mut self, text: &str, code: &str, steps: &[Move], edits: &mut Vec<LineEdit>) {
        let external = code.trim_start().starts_with("extern uint64_t ");
        let first = if external {
            code.find("uint64_t ").map(|at| at + "uint64_t ".len())
        } else {
            declaration(code)
        };
        let Some(first) = first else {
            return;
        };
        let lead = code.len() - code.trim_start().len();
        if let [step] = steps {
            let name = &code[step.place.0..step.place.1];
            let Some(retyped) = self.retyped.get(name).filter(|_| step.declares) else {
                return;
            };
            let ty = retyped.ty.clone();
            let shown = c::render(&ty, &self.display(name));
            self.note_type(&ty);
            replace(edits, text, lead, step.place.1, shown, "variable");
            return;
        }
        if !steps.is_empty() {
            return;
        }
        let Some(names) = declared(code, first) else {
            return;
        };
        if !names
            .iter()
            .any(|(_, name)| self.retyped.contains_key(name))
        {
            return;
        }
        let storage = if external { "extern " } else { "" };
        let base = text[lead + storage.len()..first]
            .trim_end_matches('*')
            .trim_end();
        // One declaration for each type, in the order of its first name.
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        let mut noted = Vec::new();
        // `int (*v1)(int)` has its name inside the type.
        let mut functions = Vec::new();
        for (stars, name) in &names {
            if let Some(retyped) = self.retyped.get(name)
                && flow::Stated::to_function(self, &retyped.ty)
            {
                noted.push(retyped.ty.clone());
                let shown = c::render(&retyped.ty, &self.display(name));
                functions.push(format!("{storage}{shown};"));
                continue;
            }
            let (spelled, name) = match self.retyped.get(name) {
                Some(retyped) => {
                    noted.push(retyped.ty.clone());
                    let name = self.display(name);
                    let shown = c::render(&retyped.ty, &name);
                    let ty = shown[..shown.len() - name.len()].to_owned();
                    let bare = ty.trim_end_matches('*').trim_end().to_owned();
                    let stars = ty.len() - ty.trim_end_matches('*').len();
                    (bare, format!("{}{name}", "*".repeat(stars)))
                }
                None => {
                    // By the name the line's own edits give it.
                    let name = edits
                        .iter()
                        .find(|edit| edit.was == *name)
                        .map_or(name.as_str(), |edit| edit.text.as_str());
                    (base.to_owned(), format!("{stars}{name}"))
                }
            };
            match groups.iter_mut().find(|(ty, _)| *ty == spelled) {
                Some((_, names)) => names.push(name),
                None => groups.push((spelled, vec![name])),
            }
        }
        for ty in &noted {
            self.note_type(ty);
        }
        let shown: Vec<String> = groups
            .iter()
            .map(|(ty, names)| format!("{storage}{ty} {};", names.join(", ")))
            .chain(functions)
            .collect();
        let end = code.trim_end().len();
        replace(edits, text, lead, end, shown.join(" "), "variable");
    }
}

/// The integer casts and parentheses around all of `from..to` that a value
/// under 2^31 comes through unchanged (casts to 4 bytes or more), as the
/// range between them.
pub(super) fn uncast(code: &str, from: usize, to: usize) -> (usize, usize) {
    let (mut from, mut to) = (from, to);
    loop {
        to = from + code[from..to].trim_end().len();
        from += code[from..to].len() - code[from..to].trim_start().len();
        if !operand::operators(code, from, to).is_empty() {
            return (from, to);
        }
        if let Some(close) = code[from..to]
            .strip_prefix('(')
            .and_then(|rest| rest.find(')'))
            && matches!(
                &code[from + 1..from + 1 + close],
                "uint32_t" | "int32_t" | "uint64_t" | "int64_t"
            )
        {
            from += close + 2;
        } else if code[from..to].starts_with('(')
            && operand::enclosing(code, from + 1, from + 1)
                .is_ok_and(|found| found.is_some_and(|(_, close)| close + 1 == to))
        {
            from += 1;
            to -= 1;
        } else {
            return (from, to);
        }
    }
}

impl Context<'_> {
    /// Every name the text shows on `lines`: an enumerator that is one of
    /// them would read as that.
    pub(super) fn taken_names(&self, lines: &[SourceLine]) -> HashSet<String> {
        lines
            .iter()
            .flat_map(|line| {
                line.tokens.iter().filter_map(|token| {
                    let start = token.start as usize;
                    line.text
                        .get(start..start + usize::from(token.len))
                        .map(str::to_owned)
                })
            })
            .chain(self.vars.values().filter_map(|var| var.name.clone()))
            .chain(self.parameter_names.values().cloned())
            .chain(self.slot_names.values().cloned())
            .collect()
    }

    /// The enum of the place at `span`, where the text reads or writes all
    /// of it.
    fn enum_place(&self, places: &[Place], (start, end): (usize, usize)) -> Option<EnumValues> {
        let place = places.iter().find(|place| {
            place.start == start && place.end <= end && matches!(place.read, Read::Integer { .. })
        })?;
        self.enum_of_type(&place.ty)
            .filter(|values| values.size == place.bytes)
    }

    /// The literals the line `code` stores into places of an enum, with the
    /// bytes of each that count.
    pub(super) fn enum_stores(
        &self,
        code: &str,
        places: &[Place],
    ) -> Vec<(usize, usize, u64, EnumValues)> {
        let mut out = Vec::new();
        if places.is_empty() {
            return out;
        }
        for store in stores(code) {
            if store.operator != "=" {
                continue;
            }
            for (from, to, width) in literals(code, store.value.0, store.value.1).0 {
                let Some(values) = self.enum_place(places, store.place) else {
                    break;
                };
                let width = width.map_or(values.size, |width| width.min(values.size));
                out.push((from, to, width, values));
            }
        }
        out
    }

    /// The names of the flags the literal at `start..end` tests, sets or
    /// clears in a value of an enum of flags: `p->flags & 6`,
    /// `p->flags |= 2`, `p->flags = p->flags | 2`.
    pub(super) fn flag_operand(
        &self,
        line: &SourceLine,
        places: &[Place],
        (start, end): (usize, usize),
        value: u64,
    ) -> Option<String> {
        let text = line.text.as_str();
        let before = text[..start].trim_end();
        let operand = [" &", " |", " ^", " &=", " |=", " ^="]
            .iter()
            .find_map(|operator| before.strip_suffix(operator))?;
        // The literal is the whole right operand.
        let after = text[end..].trim_start();
        if ![")", ";", ",", "&&", "||", "?", "|", "=="]
            .iter()
            .any(|next| after.starts_with(next))
            && !after.starts_with("!=")
        {
            return None;
        }
        let (values, _, _) = self.enum_operand(line, places, operand.trim_end().len())?;
        let bits = values.bits();
        if bits.is_empty() {
            return None;
        }
        bits.iter()
            .find(|(_, bit)| *bit == value && value <= i32::MAX as u64)
            .map(|(name, _)| crate::ident::display(name).into_owned())
            .or_else(|| values.flags(value).map(|names| format!("({names})")))
    }

    /// Names the case labels of each `switch (v1)` whose variable is one of
    /// `selectors`, which holds four bytes.
    fn selected_labels(
        &self,
        lines: &[SourceLine],
        selectors: &BTreeMap<&str, EnumValues>,
        taken: &HashSet<String>,
        edits: &mut [Vec<LineEdit>],
    ) {
        let indent = |text: &str| text.len() - text.trim_start().len();
        for (index, line) in lines.iter().enumerate() {
            let Some(values) = line
                .text
                .trim()
                .strip_prefix("switch (")
                .and_then(|rest| rest.strip_suffix(") {"))
                .and_then(|name| selectors.get(name))
            else {
                continue;
            };
            let own = indent(&line.text);
            for (at, line) in lines.iter().enumerate().skip(index + 1) {
                let text = line.text.as_str();
                if text.trim().is_empty() || indent(text) > own {
                    continue;
                }
                if !text.trim_start().starts_with("case ") {
                    if text.trim() == "default:" || text.trim_end().ends_with(':') {
                        continue;
                    }
                    break;
                }
                let mut from = own;
                for word in text[own..].split_inclusive(' ') {
                    let start = from;
                    from += word.len();
                    let number = word.trim_end().trim_end_matches(':');
                    if let Some(value) = literal_value(number)
                        && let Some(name) = values.name(value, Some(4))
                        && !taken.contains(&name)
                    {
                        replace(
                            &mut edits[at],
                            text,
                            start,
                            start + number.len(),
                            name,
                            "enumerator",
                        );
                    }
                }
            }
        }
    }

    /// Names the constants that reach an enum through the function's own
    /// variables and through conditionals: `v1 = c ? RED : BLUE;` where
    /// `v1` is what the function returns as the enum, passes to a parameter
    /// of it or stores into a place of it. A variable that holds nothing
    /// but such constants and goes nowhere else is declared as the enum:
    /// every one of them is under 2^31, which each integer type and the
    /// enum hold alike. One two enums claim, or the text computes with, is
    /// left alone.
    pub(super) fn enum_variables(
        &mut self,
        lines: &[SourceLine],
        function: &[SourceLine],
        arguments: &[Vec<EnumArgument>],
        edits: &mut [Vec<LineEdit>],
        returned: Option<&EnumValues>,
    ) {
        if returned.is_none() && arguments.iter().all(Vec::is_empty) && self.vars.is_empty() {
            return;
        }
        let taken = self.taken_names(lines);
        let shown = |values: &EnumValues, value: u64, width: Option<u64>| {
            values
                .name(value, Some(width.unwrap_or(8).min(values.size)))
                .filter(|name| !taken.contains(name))
        };
        // `f(c ? 3 : 4)`.
        for (index, arguments) in arguments.iter().enumerate() {
            let Some(code) = operand::code(&lines[index].text) else {
                continue;
            };
            for argument in arguments {
                let Some(values) = self.enum_of_type(&argument.ty) else {
                    continue;
                };
                for (from, to, width) in literals(&code, argument.start, argument.end).0 {
                    if !edits[index]
                        .iter()
                        .any(|edit| (edit.start, edit.end) == (from, to))
                        && let Some(value) = literal_value(&code[from..to])
                        && let Some(name) = shown(&values, value, width)
                        && replace(
                            &mut edits[index],
                            &lines[index].text,
                            from,
                            to,
                            name,
                            "enumerator",
                        )
                        && let Some(callee) = argument.callee
                    {
                        self.note_unseen_fold(callee);
                    }
                }
            }
        }
        let Some((codes, uses)) = uses(function, &[]) else {
            return;
        };
        /// Where a variable's value goes.
        #[derive(Default)]
        struct Flow {
            /// The enums that take it, and the callees whose prototype says so.
            takes: Vec<Ty>,
            callees: BTreeSet<u64>,
            /// The variables it is copied to.
            copies: Vec<String>,
            /// Some use computes with it.
            computed: bool,
            /// Every use is one an enum has the same value in.
            plain: bool,
            /// Every value is a literal under 2^31 or a copy.
            constant: bool,
            sources: Vec<String>,
            /// The enums of the parameters it is given.
            given: Vec<Ty>,
        }
        let mut flows: BTreeMap<&str, Flow> = BTreeMap::new();
        let ret = returned.map(|values| values.ty.clone());
        for (name, uses) in &uses {
            let spelled = self.spellings.get(name).map(String::as_str);
            if uses.declared != 1
                || !matches!(
                    spelled,
                    Some("uint32_t" | "int32_t" | "uint64_t" | "int64_t")
                )
                || self.vars.contains_key(name)
                || self.retyped.contains_key(name)
                || self.display(name) != *name
            {
                continue;
            }
            let mut flow = Flow {
                plain: true,
                constant: true,
                ..Flow::default()
            };
            let mut literal = false;
            for (line, step) in &uses.moves {
                let code = &codes[*line];
                let (from, to) = uncast(code, step.value.0, step.value.1);
                if is_value(&code[from..to]) && (from, to) == step.value {
                    flow.sources.push(code[from..to].to_owned());
                    continue;
                }
                if let Some((values, _)) = self
                    .stated
                    .contains_key(&code[from..to])
                    .then(|| self.enum_of(&code[from..to]))
                    .flatten()
                {
                    flow.given.push(values.ty);
                    continue;
                }
                let (found, whole) = literals(code, step.value.0, step.value.1);
                literal |= !found.is_empty();
                flow.constant &= whole
                    && found.iter().all(|&(from, to, _)| {
                        literal_value(&code[from..to]).is_some_and(|value| value <= i32::MAX as u64)
                    });
            }
            if !literal && flow.sources.is_empty() && flow.given.is_empty() {
                continue;
            }
            for &(line, start, end) in &uses.others {
                let code = &codes[line];
                if pointer_use(code, start, end).is_some() || code[..start].ends_with('&') {
                    flow.computed = true;
                    break;
                }
                if let Some(step) = moves(code).iter().find(|step| step.value == (start, end)) {
                    let target = &code[step.place.0..step.place.1];
                    if is_value(target) {
                        flow.copies.push(target.to_owned());
                    } else {
                        let (places, _) = self.places_of(&function[line]);
                        if self.enum_place(&places, step.place).is_some()
                            && let Some(place) =
                                places.iter().find(|place| place.start == step.place.0)
                        {
                            flow.takes.push(place.ty.clone());
                        }
                    }
                    continue;
                }
                let statement = code[..start].trim_end();
                if statement.trim_start() == "switch (" && code[end..].trim() == ") {" {
                    continue;
                }
                if (statement.ends_with(" return") || statement == "return")
                    && code[end..].trim() == ";"
                {
                    match &ret {
                        Some(ty) => flow.takes.push(ty.clone()),
                        None => flow.plain = false,
                    }
                    continue;
                }
                let after = code[end..].trim_start();
                if after.starts_with("== ")
                    || after.starts_with("!= ")
                    || statement.ends_with(" ==")
                    || statement.ends_with(" !=")
                {
                    continue;
                }
                let (_, arguments) = self.places_of(&function[line]);
                match arguments
                    .iter()
                    .find(|argument| (argument.start, argument.end) == (start, end))
                {
                    Some(argument) => {
                        flow.takes.push(argument.ty.clone());
                        flow.callees.extend(argument.callee);
                    }
                    None => flow.plain = false,
                }
            }
            flows.insert(name.as_str(), flow);
        }
        // What takes a copy takes the value.
        loop {
            let mut more: Vec<(&str, Vec<Ty>, BTreeSet<u64>)> = Vec::new();
            for (name, flow) in &flows {
                for copy in &flow.copies {
                    if let Some(to) = flows.get(copy.as_str()) {
                        let takes: Vec<Ty> = to
                            .takes
                            .iter()
                            .filter(|ty| !flow.takes.iter().any(|own| own == *ty))
                            .cloned()
                            .collect();
                        if !takes.is_empty() || !to.callees.is_subset(&flow.callees) {
                            more.push((name, takes, to.callees.clone()));
                        }
                    }
                }
            }
            if more.is_empty() {
                break;
            }
            for (name, takes, callees) in more {
                if let Some(flow) = flows.get_mut(name) {
                    for ty in takes {
                        if !flow.takes.contains(&ty) {
                            flow.takes.push(ty);
                        }
                    }
                    flow.callees.extend(callees);
                }
            }
        }
        let mut named: BTreeMap<&str, Ty> = BTreeMap::new();
        for (name, flow) in &flows {
            if let Some(first) = flow.takes.first()
                && !flow.computed
                && (flow.takes.iter().chain(&flow.given))
                    .all(|ty| flow::Stated::same(self, ty, first))
            {
                named.insert(name, self.strip(first));
            }
        }
        // A `switch` on a variable that holds the enum a parameter has and
        // constants alone.
        let selectors: BTreeMap<&str, EnumValues> = flows
            .iter()
            .filter(|(_, flow)| flow.constant && !flow.computed && flow.sources.is_empty())
            .filter_map(|(name, flow)| {
                let first = flow.given.first()?;
                flow.given
                    .iter()
                    .chain(&flow.takes)
                    .all(|ty| flow::Stated::same(self, ty, first))
                    .then_some(())?;
                let values = self.enum_of_type(first)?;
                (values.size == 4).then_some((*name, values))
            })
            .collect();
        self.selected_labels(lines, &selectors, &taken, edits);
        // Declared as the enum: with everything it is copied from and to.
        let mut anew: BTreeMap<&str, Ty> = named
            .iter()
            .filter(|(name, ty)| {
                flows[*name].plain && flows[*name].constant && self.size_of(ty) == Some(4)
            })
            .map(|(name, ty)| (*name, ty.clone()))
            .collect();
        loop {
            let before = anew.len();
            let kept: BTreeSet<&str> = anew.keys().copied().collect();
            anew.retain(|name, _| {
                let flow = &flows[*name];
                flow.sources
                    .iter()
                    .chain(&flow.copies)
                    .all(|other| kept.contains(other.as_str()))
            });
            if anew.len() == before {
                break;
            }
        }
        for (name, ty) in &anew {
            self.retyped.insert(
                (*name).to_owned(),
                Retyped {
                    ty: ty.clone(),
                    own: Own::Constant,
                },
            );
        }
        for (index, line) in lines.iter().enumerate() {
            let Some(code) = operand::code(&line.text) else {
                continue;
            };
            let steps = moves(&code);
            for step in &steps {
                let name = &code[step.place.0..step.place.1];
                let Some(values) = named.get(name).and_then(|ty| self.enum_of_type(ty)) else {
                    continue;
                };
                let mut all = true;
                for (from, to, width) in literals(&code, step.value.0, step.value.1).0 {
                    if let Some(value) = literal_value(&code[from..to])
                        && let Some(shown) = shown(&values, value, width)
                        && replace(&mut edits[index], &line.text, from, to, shown, "enumerator")
                    {
                        for callee in &flows[name].callees {
                            self.note_unseen_fold(*callee);
                        }
                    } else {
                        all = false;
                    }
                }
                if anew.contains_key(name) && all {
                    let (from, to) = uncast(&code, step.value.0, step.value.1);
                    if from > step.value.0 {
                        replace(
                            &mut edits[index],
                            &line.text,
                            step.value.0,
                            from,
                            String::new(),
                            "enumerator",
                        );
                        replace(
                            &mut edits[index],
                            &line.text,
                            to,
                            step.value.1,
                            String::new(),
                            "enumerator",
                        );
                    }
                }
            }
            // The conversion a wider variable needed.
            for (start, end) in values(&code) {
                if let Some(ty) = anew.get(&code[start..end]) {
                    let cast = format!("({})", c::render(ty, ""));
                    edits[index].retain(|edit| {
                        !(edit.start == start && edit.end == start && edit.text == cast)
                    });
                }
            }
            self.declare(&line.text, &code, &steps, &mut edits[index]);
        }
    }
}

/// The C literal of the number whose bits an integer literal gives: a zero
/// or a normal number, which its shortest digits read back to.
pub(crate) fn float_literal(bits: u64, size: u64) -> Option<String> {
    if size == 4 {
        let number = f32::from_bits(u32::try_from(bits).ok()?);
        (number == 0.0 || number.is_normal()).then(|| format!("{number:?}f"))
    } else {
        let number = f64::from_bits(bits);
        (number == 0.0 || number.is_normal()).then(|| format!("{number:?}"))
    }
}

impl Context<'_> {
    /// `p + k` passed whole as an argument, where `p` is a typed pointer:
    /// the address of the member that starts there (`&p->queue`), the
    /// outermost one, which has the address whatever its type.
    pub(super) fn member_address(
        &mut self,
        text: &str,
        start: usize,
        ident: &str,
    ) -> Option<LineEdit> {
        let declared = match self.decls.get(ident) {
            Some(decl) => decl.declared.clone()?,
            None => fields::Declared::Integer("uint64_t".into()),
        };
        let found = fields::occurrence(text, start, ident.len(), &declared, &self.structs);
        let (from, to, offset) = match found.shown {
            fields::Use::Address(access) => (found.start, found.end, access.offset),
            fields::Use::Access {
                access,
                address: true,
            } => (found.start, found.end, access.offset),
            // An integer: `p + 0x18`.
            _ => {
                let end = start + ident.len();
                // `(uint64_t)p + 0x18`, whatever `p` points to.
                let (start, step) = match text[..start].strip_suffix("(uint64_t)") {
                    Some(before) => (before.len(), 1),
                    None => (start, i64::try_from(declared.step()?).ok()?),
                };
                let rest = text[end..].strip_prefix(" + ")?;
                let length = rest
                    .bytes()
                    .take_while(|byte| byte.is_ascii_alphanumeric())
                    .count();
                let count = i64::try_from(literal_value(&rest[..length])?).ok()?;
                (start, end + 3 + length, count.checked_mul(step)?)
            }
        };
        let before = crate::decompile::guesses::before_mark(&text[..from]);
        let code = operand::code(text)?;
        let after = code[to..].trim_start();
        // A call's argument: `f(`, `, `; not a cast's or a group's.
        let argument = (before.ends_with(", ")
            || before.strip_suffix('(').is_some_and(|callee| {
                callee.ends_with(|last: char| last.is_ascii_alphanumeric() || last == '_')
            }))
            && after.starts_with([',', ')'])
            && !before.trim_start().starts_with("for (")
            && !["if", "while", "switch"]
                .iter()
                .any(|word| before.trim_start() == format!("{word} ("));
        if !argument || offset <= 0 {
            return None;
        }
        let ty = self.vars.get(ident)?.ty.clone();
        let Ty::Pointer { to: pointee, .. } = self.strip(&ty) else {
            return None;
        };
        let path = self.starts_at(&pointee, u64::try_from(offset).ok()?)?;
        let base = self.typed_base(ident, Some(&ty));
        self.note_type(&pointee);
        // A note of the bytes goes with the sum it explains.
        let mut end = to;
        if let Some(note) = text[to..].strip_prefix(" /* ")
            && let Some(close) = note.find(" */")
            && note[..close].ends_with(" bytes")
        {
            end = to + 4 + close + 3;
        }
        Some(LineEdit {
            start: from,
            end,
            text: format!("&{base}->{path}"),
            kind: "field",
            was: text[from..end].to_owned(),
        })
    }

    /// The outermost member of `ty` that starts at `offset`, where one does
    /// and no union leaves the choice open.
    fn starts_at(&self, ty: &Ty, offset: u64) -> Option<String> {
        let start = ty.clone();
        let mut path: Vec<PathStep> = Vec::new();
        let mut ty = ty.clone();
        let mut left = offset;
        for _ in 0..16 {
            if let Ty::Array { of, .. } = self.strip(&ty) {
                let element = self.size_of(&of).filter(|size| *size > 0)?;
                path.push(PathStep::Index(left / element));
                left %= element;
                if left == 0 {
                    return Some(self.member_text(&start, path));
                }
                ty = *of;
                continue;
            }
            let def = self
                .aggregate(&ty)
                .filter(|def| def.kind == DefKind::Struct)?;
            let mut holds = def.fields.iter().filter(|field| {
                self.size_of(&field.ty).is_some_and(|size| {
                    field.offset <= left && left < field.offset.saturating_add(size)
                })
            });
            let field = holds.next()?;
            if holds.next().is_some() || field.bits.is_some() || field.name.is_empty() {
                return None;
            }
            path.push(PathStep::Field(field.name.clone()));
            left -= field.offset;
            if left == 0 {
                return Some(self.member_text(&start, path));
            }
            ty = field.ty.clone();
        }
        None
    }

    /// Writes the address of a member given to a call as that of the member
    /// at the same place whose type the callee's parameter points to:
    /// `clear(&s->list.items.first)` for a `struct list *` as
    /// `clear(&s->list)`.
    pub(super) fn fitting_members(&self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        let text = &line.text;
        for token in &line.tokens {
            let (TokenKind::Function, Some(EntityRef::Address { address })) =
                (token.kind, token.entity)
            else {
                continue;
            };
            let Some(signature) = self.callee_signature(address) else {
                continue;
            };
            let after = token.start as usize + usize::from(token.len);
            if !matches!(self.abi.name, "sysv-x86_64" | "win64")
                || self.folded(address)
                || self.hidden_return(&signature) != Ok(None)
                || !text[after..].starts_with('(')
            {
                continue;
            }
            let Some((spans, _)) = argument_list(text, after) else {
                continue;
            };
            let win64 = self.abi.name == "win64";
            for (index, (&(from, to), (_, ty))) in spans.iter().zip(&signature.params).enumerate() {
                let number = calls::in_number_register(text[from..to].trim_start());
                let paired = if win64 {
                    let float = matches!(
                        self.strip(ty),
                        Ty::Base {
                            encoding: Encoding::Float,
                            size: 4 | 8,
                            ..
                        }
                    );
                    !number || float || index >= 4
                } else {
                    // The integer registers come first, a structure passed
                    // by value as each it takes.
                    index < 6 && !number && self.integer_register(ty)
                };
                if !paired {
                    break;
                }
                let from = from + text[from..to].len() - text[from..to].trim_start().len();
                // What a reference takes has rules of its own (`references`).
                let Ty::Pointer {
                    to: wanted,
                    reference: false,
                    ..
                } = self.strip(ty)
                else {
                    continue;
                };
                if self.aggregate(&wanted).is_some()
                    && let Some(shown) = members::edited(text, (from, to), edits)
                    && let Some(fitting) = self.fitting_member(line, (from, to), &shown, &wanted)
                {
                    replace(edits, text, from, to, fitting, "field");
                }
            }
        }
    }

    /// Whether an argument of type `ty` takes one integer register under
    /// System V.
    fn integer_register(&self, ty: &Ty) -> bool {
        let ty = self.strip(ty);
        self.size_of(&ty).is_some_and(|size| size <= 8)
            && match ty {
                Ty::Base { encoding, .. } => !matches!(encoding, Encoding::Float | Encoding::Other),
                Ty::Pointer { .. } => true,
                Ty::Named { kind, .. } => kind == DefKind::Enum,
                _ => false,
            }
    }

    /// `shown`, the address of a member through a pointer of the line, as
    /// that of the member of type `wanted` there, where that is another.
    fn fitting_member(
        &self,
        line: &SourceLine,
        (from, to): (usize, usize),
        shown: &str,
        wanted: &Ty,
    ) -> Option<String> {
        let (base, path) = shown.strip_prefix('&')?.split_once("->")?;
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
        if !base.chars().all(plain) || !path.chars().all(|c| plain(c) || c == '.') {
            return None;
        }
        let token = line.tokens.iter().find(|token| {
            let start = token.start as usize;
            let end = start + usize::from(token.len);
            from <= start && end <= to && self.display(&line.text[start..end]) == base
        })?;
        let start = token.start as usize;
        let var = (self.vars).get(&line.text[start..start + usize::from(token.len)])?;
        let Ty::Pointer { to: pointee, .. } = self.strip(&var.ty) else {
            return None;
        };
        // The members named, each with where it ends in the text, then those
        // at the start of the last.
        let mut ty = *pointee;
        let mut same = Vec::new();
        let mut end = base.len() + "&->".len();
        for name in path.split('.') {
            let def = (self.aggregate(&ty)).filter(|def| def.kind == DefKind::Struct)?;
            let field = (def.fields.iter())
                .find(|field| crate::ident::display(&field.name) == name && field.bits.is_none())?;
            if field.offset != 0 {
                same.clear();
            }
            end += name.len();
            ty = field.ty.clone();
            same.push((shown[..end].to_owned(), ty.clone()));
            end += 1;
        }
        for _ in 0..16 {
            let Some(def) = (self.aggregate(&ty)).filter(|def| def.kind == DefKind::Struct) else {
                break;
            };
            let mut first = (def.fields.iter())
                .filter(|field| field.offset == 0 && self.size_of(&field.ty) != Some(0));
            let (Some(field), None) = (first.next(), first.next()) else {
                break;
            };
            if field.name.is_empty() || field.bits.is_some() {
                break;
            }
            let (text, _) = same.last()?;
            let text = format!("{text}.{}", crate::ident::display(&field.name));
            ty = field.ty.clone();
            same.push((text, ty.clone()));
        }
        let wanted = self.canonical(wanted, 0);
        let mut fitting = (0..same.len()).filter(|&at| self.canonical(&same[at].1, 0) == wanted);
        let mut at = fitting.next()?;
        if fitting.next().is_some() {
            return None;
        }
        // An object is given as its base without naming that.
        let last = |text: &str| bases::is_base(text.rsplit(['.', '>']).next().unwrap_or(text));
        while last(&same[at].0) {
            at = at.checked_sub(1)?;
        }
        // The source has no name for a base on the way to the member.
        let (_, members) = same[at].0.split_once("->")?;
        if !(members.split('.')).all(|name| name.chars().all(plain) && !bases::is_base(name)) {
            return None;
        }
        (same[at].0 != shown).then(|| same[at].0.clone())
    }

    /// Leaves out what a `void` function's text returns: the header says that
    /// nobody reads it. A value whose computing does nothing else goes; a
    /// call that returns something is made, then `return;` but at the `last`
    /// line of the body. `known`: the function is known to return
    /// nothing, whatever its text says.
    pub(super) fn no_result(
        &self,
        line: &SourceLine,
        last: bool,
        known: bool,
        edits: &mut Vec<LineEdit>,
    ) {
        let text = line.text.as_str();
        let Some(code) = operand::code(text) else {
            return;
        };
        let Some(keyword) = return_keyword(&code) else {
            return;
        };
        let from = keyword + "return".len();
        let Some(semi) = code.trim_end().strip_suffix(';').map(str::len) else {
            return;
        };
        let value = code[from.min(semi)..semi].trim();
        if value.is_empty() || value.contains(';') {
            return;
        }
        // The bits of a number are computed without a call, and so are the
        // lanes of a vector.
        let plain = vector_values(value, |name| {
            (self.spellings.get(name)).is_some_and(|spelling| {
                matches!(spelling.as_str(), "__m128" | "__m128d" | "__m128i")
            })
        })
        .replace("__float_bits(", "(")
        .replace("__double_bits(", "(");
        // The address of a global takes no load.
        let plain = if known {
            plain.replace("&g_", "&")
        } else {
            plain
        };
        if !value.contains('?') && self.reads_nothing(&plain) {
            replace(edits, text, from, semi, String::new(), "return");
            return;
        }
        let start = semi - code[from..semi].trim_start().len();
        if !self.is_call(line, &code, start, start + value.len()) {
            return;
        }
        // `return f();` of a function that returns nothing says as much.
        let nothing = !known
            && line.tokens.iter().any(|token| {
                token.start as usize == start
                    && called(token)
                        .and_then(|address| self.callee_signature(address))
                        .is_some_and(|signature| matches!(signature.ret, None | Some(Ty::Void)))
            });
        if nothing
            || edits
                .iter()
                .any(|edit| edit.start < start && edit.end > keyword)
        {
            return;
        }
        let alone = code[..keyword].trim().is_empty();
        // The parentheses around a call through a pointer.
        let wrapped = value.starts_with('(')
            && operand::enclosing(&code, start + 1, start + 1)
                == Ok(Some((start, start + value.len() - 1)))
            // They stay where an edit has one of them.
            && !edits.iter().any(|edit| {
                let has = |at: usize| edit.start <= at && at < edit.end;
                has(start) || has(start + value.len() - 1)
            });
        let start = start + usize::from(wrapped);
        if wrapped {
            edits.push(LineEdit {
                start: start + value.len() - 2,
                end: start + value.len() - 1,
                text: String::new(),
                kind: "return",
                was: ")".to_owned(),
            });
        }
        edits.push(LineEdit {
            start: keyword,
            end: start,
            text: if alone { "" } else { "{ " }.to_owned(),
            kind: "return",
            was: text[keyword..start].to_owned(),
        });
        if !(alone && last) {
            edits.push(LineEdit {
                start: semi + 1,
                end: semi + 1,
                text: if alone { " return;" } else { " return; }" }.to_owned(),
                kind: "return",
                was: String::new(),
            });
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
    }

    /// The function `signature` as the convention has it called where it
    /// returns its result in memory: a pointer to the result is one more
    /// parameter, and what it returns in RAX.
    pub(super) fn lowered(&self, signature: &Signature) -> Option<Signature> {
        if !matches!(self.abi.name, "sysv-x86_64" | "win64") {
            return None;
        }
        let at = self
            .hidden_return(signature)
            .ok()
            .flatten()
            .filter(|at| *at <= signature.params.len())?;
        // The function writes the result, `const` or not.
        let mut to = signature.ret.clone()?;
        while let Ty::Qualified {
            ty,
            is_volatile: false,
            ..
        } = to
        {
            to = *ty;
        }
        let pointer = Ty::Pointer {
            to: Box::new(to),
            size: self.abi.pointer_size,
            reference: false,
        };
        let mut lowered = signature.clone();
        lowered.ret = Some(pointer.clone());
        lowered
            .params
            .insert(at, ("__return_storage_ptr".to_owned(), pointer));
        Some(lowered)
    }

    /// The function `signature` as Microsoft x64 has it called: of a class
    /// that is not 1, 2, 4 or 8 bytes the caller makes a copy and passes its
    /// address. One of those sizes is passed as its bytes, or by address where
    /// it has a copy constructor: only where the debug information says so
    /// ([`TypeDef::passed_in_memory`]). A class that may be one of several,
    /// of different sizes, has none here and stays as it is.
    pub(super) fn by_address(&self, mut signature: Signature) -> Signature {
        if self.abi.name != "win64" || signature.calling_convention.as_deref() == Some("vectorcall")
        {
            return signature;
        }
        for (_, ty) in &mut signature.params {
            let class = matches!(
                self.strip(ty),
                Ty::Named { kind: DefKind::Struct | DefKind::Union, name }
                    if !name.starts_with("__m")
            );
            let address = class
                && match self.size_of(ty) {
                    None | Some(0) => false,
                    Some(1 | 2 | 4 | 8) => {
                        (self.aggregate(ty)).is_some_and(|def| def.passed_in_memory)
                    }
                    Some(_) => true,
                };
            if address {
                *ty = Ty::Pointer {
                    to: Box::new(ty.clone()),
                    size: self.abi.pointer_size,
                    reference: false,
                };
            }
        }
        signature
    }
}

/// The line above the header that says what the code shows of the return
/// type.
const RETURN_TYPE: &str = "// return type: ";

/// What it says of a function whose prototype states that it returns nothing.
pub(crate) const STATED_VOID: &str = "// return type: void (the prototype states it)";
/// Marks the call of a function returning nothing whose line declares a variable
/// other lines need. No text shown has it.
pub(crate) const GIVES_NOTHING: &str = "/* gives nothing */";

/// Whether the `evidence` of a function's return type
/// (`crate::decompile::return_type`) has a caller, or the C runtime, read
/// what the function leaves in RAX or XMM0.
pub(crate) fn caller_reads(evidence: &str) -> bool {
    [
        " call site reads ",
        " call sites read ",
        " runtime reads EAX ",
    ]
    .iter()
    .any(|reads| evidence.contains(reads))
}

/// `value` for [`super::pure_argument`]: without the names of the intrinsics
/// that compute a vector from their operands alone, and without the lane
/// read from a name that `vector` says is one (`v1[2]`).
fn vector_values(value: &str, vector: impl Fn(&str) -> bool) -> String {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut plain = String::new();
    let mut rest = value;
    while let Some(start) = rest.find(word) {
        plain.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
        let (name, after) = rest.split_at(end);
        rest = after;
        let computes = name == "_MM_SHUFFLE"
            || name.strip_prefix("_mm_").is_some_and(|operation| {
                [
                    "set1_",
                    "setr_",
                    "set_",
                    "unpacklo_",
                    "unpackhi_",
                    "movelh_",
                    "movehl_",
                    "move_ss",
                    "move_sd",
                    "shuffle_",
                    "cast",
                    "cvtss_f32",
                    "cvtsd_f64",
                    "cvtsi",
                    "and_",
                    "or_",
                    "xor_",
                    "andnot_",
                    "add_",
                    "sub_",
                    "mul_",
                ]
                .iter()
                .any(|start| operation.starts_with(start))
            });
        if computes && rest.starts_with('(') {
            continue;
        }
        // `0.5f`: a number, no member.
        if name.starts_with(|c: char| c.is_ascii_digit())
            && let Some(fraction) = rest.strip_prefix('.')
        {
            plain.push('0');
            rest = fraction.trim_start_matches(word);
            continue;
        }
        if name.starts_with("_mm_setzero_") && rest.starts_with("()") {
            plain.push('0');
            rest = &rest[2..];
            continue;
        }
        plain.push_str(name);
        if vector(name)
            && let Some((lane, after)) = rest.strip_prefix('[').and_then(|at| at.split_once(']'))
            && lane.len() == 1
            && lane.bytes().all(|b| b.is_ascii_digit())
        {
            rest = after;
        }
    }
    plain.push_str(rest);
    plain
}

/// Where `line` says what the code alone shows of the return type, says that
/// the prototype states that the function returns nothing. That it never
/// returns no prototype says.
pub(super) fn stated_void(line: &SourceLine, edits: &mut Vec<LineEdit>) {
    let text = line.text.as_str();
    let Some(claim) = text.strip_prefix(RETURN_TYPE) else {
        return;
    };
    let shown = match claim {
        "unknown (never returns)" => "// never returns",
        _ if claim.starts_with("unknown (") || claim.starts_with("inferred void (") => STATED_VOID,
        _ => return,
    };
    edits.clear();
    edits.push(LineEdit {
        start: 0,
        end: text.len(),
        text: shown.to_owned(),
        kind: "return",
        was: text.to_owned(),
    });
}

/// Shows `new` in place of `start..end` of `text` and of every edit inside
/// it; false, and nothing changed, where an edit covers part of it only.
pub(super) fn replace(
    edits: &mut Vec<LineEdit>,
    text: &str,
    start: usize,
    end: usize,
    new: String,
    kind: &'static str,
) -> bool {
    let inside = |edit: &LineEdit| start <= edit.start && edit.end <= end;
    if edits
        .iter()
        .any(|edit| !inside(edit) && edit.start < end && start < edit.end)
    {
        return false;
    }
    // An insertion at either end belongs to what stands beside.
    edits.retain(|edit| {
        !inside(edit) || edit.start == edit.end && (edit.start == start || edit.start == end)
    });
    edits.push(LineEdit {
        start,
        end,
        text: new,
        kind,
        was: text[start..end].to_owned(),
    });
    edits.sort_by_key(|edit| (edit.start, edit.end));
    true
}

/// Whether `text` ends in a load through a conversion (`*(uint64_t*)`).
fn cast_star(text: &str) -> bool {
    text.strip_suffix("*)")
        .and_then(|rest| {
            Some(&rest[..rest.rfind(['(', ')'])?])
                .filter(|open| rest[open.len()..].starts_with('('))
        })
        .is_some_and(unary_star)
}

/// Whether the statement of the variable at `start..end` of `code` may write
/// through it: `*v = 0;`, `*(uint32_t*)(v + 4) = 0;`, `v[1]++;`. True for what
/// a call given `v` returns as well.
pub(in crate::types) fn stored_through(code: &str, start: usize, end: usize) -> bool {
    let bytes = code.as_bytes();
    if code[..start].ends_with("++*") || code[..start].ends_with("--*") {
        return true;
    }
    let bare = !unary_star(&code[..start]) && !cast_star(&code[..start]);
    if bare && code[end..].starts_with(" = ") {
        return false;
    }
    let (mut depth, mut inner) = (0_usize, start);
    for at in end..bytes.len() {
        match bytes[at] {
            b'(' | b'[' => depth += 1,
            b')' | b']' if depth > 0 => depth -= 1,
            // An index is not written through.
            b']' => return false,
            b')' => {
                let Ok(Some((open, _))) = operand::enclosing(code, inner, at) else {
                    return true;
                };
                inner = open;
                if ["if", "while", "for", "switch"]
                    .iter()
                    .any(|word| code[..open].trim_end().ends_with(word))
                {
                    return false;
                }
            }
            b';' | b',' | b'{' if depth == 0 => return false,
            b'+' | b'-' if depth == 0 && at > end && bytes[at] == bytes[at - 1] => return true,
            b'=' if depth == 0 => {
                let before = &code[..at];
                let compares = bytes.get(at + 1) == Some(&b'=')
                    || before.ends_with(['=', '!'])
                    || before.ends_with(['<', '>'])
                        && !before.ends_with("<<")
                        && !before.ends_with(">>");
                if !compares {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether the variable at `start..end` of `code` stands where a pointer in
/// place of an integer of its width gives C the same value: not updated, no
/// address taken, no arm of a conditional (whose other arm may be an
/// integer), no floating-point conversion, subscript or selector.
fn pointer_reads(code: &str, start: usize, end: usize) -> bool {
    let before = &code[..start];
    let after = code[end..].trim_start();
    if pointer_use(code, start, end) == Some(PointerUse::Updated)
        || before.ends_with('&')
            && !before.ends_with("&&")
            // `&p->f` and `&p[k]` are addresses in what `p` points to.
            && !after.starts_with("->")
            && !after.starts_with('[')
        || before.ends_with('[')
        || before.ends_with("switch (")
        // `(double)p[3]` converts what `p` points to.
        || !after.starts_with("->")
            && !after.starts_with('[')
            && ["(float)", "(double)", "(long double)"]
                .iter()
                .any(|cast| before.ends_with(cast))
        // `*p = v;` and `*(uint64_t*)p = v;` store through `p`.
        || after.starts_with("= ") && !unary_star(before) && !cast_star(before)
    {
        return false;
    }
    // An arm: `? v`, `: v`, `v :`.
    let before = before.trim_end();
    !(before.ends_with(['?', ':']) || after.starts_with(':'))
}

/// What stands around `start..end` of `code` between brackets or commas, all
/// the parentheses that hold nothing else included, and whether that is an
/// argument of a call; else it is the statement, whole. None where it is
/// neither.
fn segment(code: &str, (start, end): (usize, usize)) -> Option<(usize, usize, bool)> {
    let (mut start, mut end) = (start, end);
    for _ in 0..8 {
        let Some((open, close)) = operand::enclosing(code, start, end).ok()? else {
            return Some((start, end, false));
        };
        if !code[open..].starts_with('(') {
            return None;
        }
        // The commas at this level.
        let (mut from, mut to) = (open + 1, close);
        let mut depth = 0_i32;
        for (at, byte) in code.bytes().enumerate().take(close).skip(open + 1) {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b',' if depth == 0 && at < start => from = at + 1,
                b',' if depth == 0 && at >= end && to == close => to = at,
                _ => {}
            }
        }
        let before = code[..open].trim_end();
        let name = &before[before.trim_end_matches(|c: char| word_char(c)).len()..];
        let called = before.ends_with([')', '>', ']'])
            || !name.is_empty() && !matches!(name, "if" | "while" | "switch" | "for" | "return");
        if called {
            // `(uint32_t)(...)` converts, `(*v1)(...)` and
            // `(**(uint64_t*)(*v1 + 8))(...)` call.
            let converts = operand::conversion(code, open)
                .is_some_and(|(_, spelling)| !spelling.starts_with('*'));
            return (!converts).then_some((from, to, true));
        }
        if (from, to) != (open + 1, close) || matches!(name, "if" | "while" | "switch" | "for") {
            return None;
        }
        (start, end) = (open, close + 1);
    }
    None
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The bytes the text reads or writes through the pointer `start..end` of
/// `code`, at it or at a sum with it; 0 where it names a field. `element` is
/// what `p[k]` and `*p` are of. None where the line does neither.
fn read_through(code: &str, start: usize, end: usize, element: u64) -> Option<u64> {
    let after = &code[end..];
    if after.starts_with("->") {
        return Some(0);
    }
    if after.starts_with('[') || code[..start].ends_with('*') && unary_star(&code[..start]) {
        return Some(element);
    }
    let (mut from, mut to) = (start, end);
    loop {
        while let Some((open, spelled)) = operand::conversion(code, from) {
            if let Some(pointee) = spelled.strip_suffix('*')
                && code[..open].ends_with('*')
            {
                return Some(fields::spelling_bytes(pointee.trim_end()).unwrap_or(0));
            }
            if cast_size(spelled).is_none() && !spelled.ends_with('*') {
                return None;
            }
            from = open;
        }
        let (open, close) = operand::enclosing(code, from, to).ok()??;
        let sum = |operator: &operand::Operator| matches!(operator.text, "+" | "-");
        if code[open..].starts_with('[')
            || code[..open].bytes().last().is_some_and(word)
            || !(operand::operators(code, open + 1, close).iter()).all(sum)
        {
            return None;
        }
        (from, to) = (open, close + 1);
    }
}

/// Whether only the low `bits` bits of the value at `start..end` of `text`
/// reach what the line computes: shifted down and masked by constants that
/// leave none of the bits above (`!((flags >> 25) & 1)`).
pub(super) fn shifted_out(text: &str, start: usize, end: usize, bits: u64) -> bool {
    let shifted = || {
        let before = text[..start].strip_suffix('(')?;
        let whole = before.ends_with('(')
            || ["= ", "return ", "&& ", "|| "]
                .iter()
                .any(|lead| before.ends_with(lead));
        let (count, rest) = text[end..].strip_prefix(" >> ")?.split_once(") & ")?;
        let length = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric())
            .count();
        let mask = literal_value(&rest[..length])?;
        let ends = [")", ";", " &&", " ||", " ?"]
            .iter()
            .any(|next| rest[length..].starts_with(next));
        let used = literal_value(count)?.checked_add(u64::from(64 - mask.leading_zeros()))?;
        Some(whole && ends && used <= bits)
    };
    shifted() == Some(true)
}

/// Whether only the low `bits` bits of the 64-bit value at `start..end` of
/// `text` reach what the line computes: shifted up by a constant that moves
/// the others out of its 64 bits (`lo | (hi << 0x20)`).
pub(super) fn shifted_up(text: &str, start: usize, end: usize, bits: u64) -> bool {
    let shifted = || {
        let whole = ["(", "= ", "| ", "^ ", "return "]
            .iter()
            .any(|lead| text[..start].ends_with(lead));
        let rest = text[end..].strip_prefix(" << ")?;
        let length = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric())
            .count();
        let count = literal_value(&rest[..length])?;
        let ends = [")", ";", ",", " |", " ^", " }"]
            .iter()
            .any(|next| rest[length..].starts_with(next));
        Some(whole && ends && count < 64 && count.checked_add(bits)? >= 64)
    };
    shifted() == Some(true)
}

/// Whether `from..to` of `code` is there and holds spaces only.
fn blank(code: &str, from: usize, to: usize) -> bool {
    code.get(from..to)
        .is_some_and(|between| between.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_through_a_variable_is_told_from_a_read() {
        let stored = |text: &str| {
            let start = text.find("v1").expect(text);
            stored_through(text, start, start + 2)
        };
        for text in [
            "*v1 = 0;",
            "*(uint8_t*)v1 = 0;",
            "*(uint32_t*)(v1 + 4) = v2;",
            "if (v2 == 3) *(uint8_t*)((v1 + v2) + 1) = 0;",
            "v1[2] = 0;",
            "v1[v2 + 1] |= 4;",
            "*(uint32_t*)v1 <<= 2;",
            "v1->field_8 = 0;",
            "v1[1]++;",
            "(*v1)++;",
            "++*v1;",
        ] {
            assert!(stored(text), "{text}");
        }
        for text in [
            "v1 = v2;",
            "if (*v1 == 0) v2 = 3;",
            "if (v2 <= *v1 && *v1 >= 3) v2 = 3;",
            "while (v1[v2] != 0) v2 += 1;",
            "v3 = v1[2];",
            "v3[*v1] = 2;",
            "sub_9000(v1, v2);",
            "for (v3 = v1; *v3 != 0; v3 += 1) {",
            "return v1;",
        ] {
            assert!(!stored(text), "{text}");
        }
    }

    /// `x << 32` of 64 bits keeps the low 32 of `x`, `x << 31` one more;
    /// `x << 32` of a wider conversion keeps all of them.
    #[test]
    fn a_shift_up_keeps_the_low_bits_alone() {
        let low = |text: &str| {
            let start = text.find("rsi").unwrap();
            shifted_up(text, start, start + 3, 32)
        };
        assert!(low("    return v1 | (rsi << 0x20);"));
        assert!(low("    return (zw_rax_rdx){ v1 | (rsi << 0x20), 1 };"));
        assert!(low("    v1 = rsi << 0x28;"));
        assert!(!low("    return v1 | (rsi << 0x1f);"));
        assert!(!low("    return v1 | ((uint128_t)rsi << 0x20);"));
        assert!(!low("    return v1 / rsi << 0x20;"));
        assert!(!low("    return v1 | (rsi << 0x20 >> 3);"));
        assert!(!low("    return v1 | (rsi << v2);"));
    }

    /// Vectors made of variables and numbers, and their lanes, are values; a
    /// load, an element of an array, a call and a conversion that rounds as
    /// MXCSR says are not.
    #[test]
    fn a_vector_of_variables_is_a_value() {
        let vector = |name: &str| name == "v1" || name == "xmm0";
        for (text, value) in [
            ("_mm_setr_ps(v1[0], v1[1], xmm0[1], 0.0f)", true),
            (
                "_mm_shuffle_ps(v1, _mm_setzero_ps(), _MM_SHUFFLE(1, 0, 1, 0))",
                true,
            ),
            ("(uint128_t)_mm_set1_ps(-1.5f)", true),
            ("_mm_unpacklo_ps(v1, *(__m128*)rdi)", false),
            ("_mm_setr_ps(v2[0], v1[1], 0.0f, 0.0f)", false),
            ("_mm_setr_ps(v1[v2], v1[1], 0.0f, 0.0f)", false),
            ("_mm_setr_ps(rdi->field_4, 0.0f, 0.0f, 0.0f)", false),
            ("_mm_setr_ps(f(v2), 0.0f, 0.0f, 0.0f)", false),
            ("_mm_loadl_epi64(v2)", false),
            ("_mm_cvtss_si32(v1)", false),
            ("_mm_setzero_ps", true),
        ] {
            let plain = vector_values(text, vector);
            assert_eq!(pure_argument(&plain), value, "{text}: {plain}");
        }
    }

    /// The conditional is an argument of a call by a name or a pointer, or
    /// the statement; not the operand of a conversion, a condition or an
    /// index.
    #[test]
    fn a_conditional_is_an_argument_or_the_statement() {
        for (text, around) in [
            ("show((v1 != 0 ? v1 : 0), 1);", Some("(v1 != 0 ? v1 : 0)")),
            (
                "(**(uint64_t*)(*v4 + 8))(v4, (c ? v1 : 0), 2);",
                Some("(c ? v1 : 0)"),
            ),
            ("(*v4[2])(v4, c ? v1 : 0);", Some("c ? v1 : 0")),
            ("v2->Set(f(3, 4), c ? v1 : 0, f(5));", Some("c ? v1 : 0")),
            ("show((uint32_t)(c ? v1 : 0), 1);", None),
            ("if (c ? v1 : 0) return;", None),
            ("v2 = v3[c ? v1 : 0];", None),
        ] {
            let start = text.find("v1 :").unwrap();
            let found = segment(text, (start, start + 2));
            assert_eq!(
                found.map(|(from, to, _)| text[from..to].trim()),
                around,
                "{text}"
            );
        }
        // Parentheses of a sum are no argument.
        let text = "g_5000 = (c ? v1 : 0) + v3;";
        let start = text.find("v1 :").unwrap();
        assert!(!segment(text, (start, start + 2)).is_some_and(|(_, _, argument)| argument));
    }

    /// `(flags >> 25) & 1` of a 32-bit `flags` is the same whatever the
    /// upper half of the register held; one bit more, or a use of what is
    /// above the mask, is not.
    #[test]
    fn only_bits_below_the_width_reach_a_shifted_mask() {
        for (text, whole) in [
            ("return (rcx >> 25) & 1;", true),
            ("return (rcx >> 31) & 1;", true),
            ("return (rcx >> 31) & 3;", false),
            ("return (rcx >> 32) & 1;", false),
            ("return (rcx >> 25) & v1;", false),
            ("return (rcx >> 25);", false),
            ("return ~(rcx >> 25) & 1;", false),
            ("return (rcx >> 25) & 1 | v1;", false),
        ] {
            let start = text.find("rcx").unwrap();
            assert_eq!(shifted_out(text, start, start + 3, 32), whole, "{text}");
        }
    }
}
