//! Variables that only mirror a member. A compiler keeps `list.data` in a
//! register over stores that do not reach it, and loads it again after those
//! that may:
//!
//! ```c
//! v3 = list.data;
//! list.size = 0;
//! if (v3 != 0) { free(v3); list.data = 0; v3 = 0; }
//! list.elements = v3;
//! ```
//!
//! Where each value `v3` gets is what the member holds then, and nothing
//! between that and a use can change the member, the uses name the member.
//! Loaded again or cleared with it, `v3` was no variable of the source: one
//! would have kept its value. A copy made once may have been, and stays.
//!
//! The text may then read the member twice where the code reads it once,
//! which another thread's store tells apart. The header says that there is
//! none; where the code shows that there may be one, the variable stays.

use super::*;
use crate::decompile::guesses;
use crate::types::places;

/// Stands for a line this module took out, until the readable view leaves it
/// out (`crate::decompile::guesses`).
pub(crate) const READ_IN_PLACE: &str = "// read where it is used";

/// A name the text declares with a structure, or a pointer to one.
struct Root {
    ty: Ty,
    pointer: bool,
}

/// A member the types place: `size` bytes at `offset` of what `root` is, or
/// (`pointer`) points to.
pub(super) struct Member {
    root: String,
    pointer: bool,
    offset: u64,
    pub(super) size: u64,
    pub(super) ty: Ty,
}

/// What a line does to memory and variables.
#[derive(Default)]
struct Step {
    /// It may store anywhere.
    anywhere: bool,
    /// The variables of the function it gives a value.
    assigned: Vec<String>,
    /// It is the statement `name = value;`, `name` such a variable.
    whole: Option<(String, String)>,
    /// It is a store to a member, of this constant if it is one.
    store: Option<(Member, Option<String>)>,
    /// It is one assignment without a call, which stores after it has read
    /// all it reads.
    simple: bool,
    /// Where the lists of its calls open.
    calls: Vec<usize>,
}

/// What is known where a line starts, about one variable and one member.
#[derive(Clone, PartialEq, Default)]
struct Known {
    same: bool,
    /// The constant the member holds, and the one the variable does.
    member: Option<String>,
    variable: Option<String>,
}

impl Known {
    fn settled(mut self) -> Self {
        self.same |= self.member.is_some() && self.member == self.variable;
        self
    }

    fn meet(&self, other: &Known) -> Known {
        let both = |a: &Option<String>, b: &Option<String>| a.clone().filter(|_| a == b);
        Known {
            same: self.same && other.same,
            member: both(&self.member, &other.member),
            variable: both(&self.variable, &other.variable),
        }
    }

    /// The member may have changed.
    fn forget(&mut self) {
        self.same = false;
        self.member = None;
    }
}

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn identifier(text: &str) -> bool {
    !text.is_empty() && !text.as_bytes()[0].is_ascii_digit() && text.bytes().all(word)
}

/// Where `code` names the variable `name`, members of that name aside.
pub(super) fn mentions(code: &str, name: &str) -> Vec<usize> {
    let bytes = code.as_bytes();
    code.match_indices(name)
        .map(|(at, _)| at)
        .filter(|&at| {
            let before = code[..at].trim_end();
            !(at > 0 && word(bytes[at - 1]))
                && !bytes.get(at + name.len()).copied().is_some_and(word)
                && !before.ends_with('.')
                && !before.ends_with("->")
        })
        .collect()
}

/// A constant as the text spells it.
fn constant(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    matches!(text, "nullptr" | "true" | "false")
        || digits.starts_with(|c: char| c.is_ascii_digit())
            && digits
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.')
}

/// Splits `text` at the commas outside brackets of any kind.
fn pieces(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut from) = (0i32, 0);
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'(' | b'<' | b'[' => depth += 1,
            b')' | b'>' | b']' => depth -= 1,
            b',' if depth == 0 => {
                out.push(&text[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    out.push(&text[from..]);
    out
}

/// The type and the name of one declaration, `struct list *v1`.
pub(super) fn declared(text: &str) -> Option<(&str, &str)> {
    let text = text.trim();
    let name = text.rsplit([' ', '*']).next()?;
    let spelling = text[..text.len() - name.len()].trim_end();
    let first = spelling.split(' ').next()?;
    (identifier(name)
        && !spelling.is_empty()
        && !matches!(first, "return" | "goto" | "case" | "else" | "throw")
        && spelling
            .bytes()
            .all(|b| word(b) || matches!(b, b' ' | b'*' | b'<' | b'>' | b',' | b':')))
    .then_some((spelling, name))
}

/// Where the lists of the calls in `code` open: every bracket that does not
/// certainly group, cast or belong to a keyword. A cast of a value in
/// brackets counts as one.
pub(super) fn calls(code: &str) -> Vec<usize> {
    let bytes = code.as_bytes();
    let scan = crate::decompile::scan::Scan::of(code);
    let listed = scan.lists();
    (1..bytes.len())
        .filter(|&at| {
            bytes[at] == b'('
                && (word(bytes[at - 1])
                    || matches!(bytes[at - 1], b')' | b']' | b'>' | b'\'' | b'`' | b'"')
                    || listed.contains(&at))
        })
        .collect()
}

/// Where the assignments of `code` stand, `=` and `+=` alike.
pub(super) fn assignments(code: &str) -> Vec<usize> {
    let bytes = code.as_bytes();
    (1..bytes.len())
        .filter(|&at| {
            bytes[at] == b'='
                && bytes.get(at + 1) != Some(&b'=')
                && !matches!(bytes[at - 1], b'=' | b'!')
                && (!matches!(bytes[at - 1], b'<' | b'>') || bytes[at - 2] == bytes[at - 1])
        })
        .collect()
}

/// Whether the integer type `spelling` is signed, and its bytes.
pub(super) fn integer(spelling: &str) -> Option<(bool, u32)> {
    Some(match spelling {
        "int8_t" => (true, 1),
        "uint8_t" => (false, 1),
        "short" | "int16_t" => (true, 2),
        "unsigned short" | "uint16_t" => (false, 2),
        "int" | "int32_t" => (true, 4),
        "unsigned int" | "uint32_t" => (false, 4),
        "int64_t" => (true, 8),
        "uint64_t" => (false, 8),
        _ => return None,
    })
}

/// `(uint32_t)list.size`: the type and the value.
fn cast(text: &str) -> Option<(&str, &str)> {
    let (spelling, value) = text.strip_prefix('(')?.split_once(')')?;
    integer(spelling).map(|_| (spelling, value))
}

pub(super) struct Body<'c> {
    pub(super) context: &'c Context<'c>,
    roots: HashMap<String, Root>,
    /// The function's own variables no text takes the address of, and how
    /// each is declared; `None` for one declared beside others or twice.
    locals: HashMap<String, Option<String>>,
    /// The parameters that are objects of the caller's.
    references: Vec<String>,
    /// The global arrays the text declares.
    arrays: BTreeSet<String>,
    /// The parameters, where no text takes the address of one.
    parameters: BTreeSet<String>,
}

impl Body<'_> {
    /// Whether `name` is a variable of the function's own that no text takes
    /// the address of.
    pub(super) fn own(&self, name: &str) -> bool {
        self.locals.contains_key(name) || self.parameters.contains(name)
    }

    /// The type the variable `name` of the function's own is declared with,
    /// once and alone.
    pub(super) fn declared_as(&self, name: &str) -> Option<&str> {
        self.locals.get(name)?.as_deref()
    }

    /// Whether `path` is an array, `g_table` or `p->rows`: an index of
    /// anything else reads the pointer it is.
    pub(super) fn array(&self, path: &str) -> bool {
        self.arrays.contains(path)
            || (self.member(path))
                .is_some_and(|member| matches!(self.context.strip(&member.ty), Ty::Array { .. }))
    }

    /// The member `text` names: `list.data`, `p->list.size`.
    pub(super) fn member(&self, text: &str) -> Option<Member> {
        let length = text.bytes().take_while(|&b| word(b)).count();
        let (name, mut rest) = text.split_at(length);
        let root = self.roots.get(name)?;
        rest = rest.strip_prefix(if root.pointer { "->" } else { "." })?;
        let mut ty = root.ty.clone();
        let mut offset = 0u64;
        loop {
            let length = rest.bytes().take_while(|&b| word(b)).count();
            let def = self.context.aggregate(&ty)?;
            // `std::atomic<int>`: made for others to write.
            if def.name.to_ascii_lowercase().contains("atomic") {
                return None;
            }
            let (at, member) = self.placed(&def, &rest[..length], 0)?;
            if self.volatile(&member) {
                return None;
            }
            offset = offset.checked_add(at)?;
            ty = member;
            rest = &rest[length..];
            if rest.is_empty() {
                break;
            }
            rest = rest.strip_prefix('.')?;
        }
        Some(Member {
            root: name.to_owned(),
            pointer: root.pointer,
            offset,
            size: self.context.size_of(&ty)?,
            ty,
        })
    }

    /// The offset and type of the member of `def` called `name`, or of the
    /// one base that has it. A bit-field has no bytes of its own.
    fn placed(&self, def: &TypeDef, name: &str, depth: usize) -> Option<(u64, Ty)> {
        let mut named = def.fields.iter().filter(|field| field.name == name);
        if let Some(field) = named.next() {
            return (named.next().is_none() && field.bits.is_none())
                .then(|| (field.offset, field.ty.clone()));
        }
        if depth > 16 {
            return None;
        }
        let mut found = (def.fields.iter())
            .filter(|field| field.name.starts_with("__base_"))
            .filter_map(|field| {
                let base = self.context.aggregate(&field.ty)?;
                let (offset, ty) = self.placed(&base, name, depth + 1)?;
                Some((field.offset.checked_add(offset)?, ty))
            });
        let place = found.next()?;
        found.next().is_none().then_some(place)
    }

    /// Whether `ty` is `volatile`, itself or through a typedef.
    pub(super) fn volatile(&self, ty: &Ty) -> bool {
        let mut ty = ty.clone();
        for _ in 0..32 {
            ty = match ty {
                Ty::Qualified {
                    is_volatile: true, ..
                } => return true,
                Ty::Qualified { ty, .. } => *ty,
                Ty::Array { of, .. } => *of,
                Ty::Named {
                    kind: DefKind::Typedef,
                    ref name,
                } => match self
                    .context
                    .resolvers
                    .lookup(DefKind::Typedef, name)
                    .and_then(|def| def.target)
                {
                    Some(target) => target,
                    None => return true,
                },
                _ => return false,
            };
        }
        true
    }

    /// Whether a variable declared `spelling` has the values and the
    /// arithmetic of a member of type `ty`.
    pub(super) fn alike(&self, spelling: &str, ty: &Ty) -> bool {
        let ty = self.context.strip(ty);
        if spelling == c::render(&ty, "").trim_end() {
            return matches!(ty, Ty::Base { .. } | Ty::Pointer { .. })
                || matches!(
                    ty,
                    Ty::Named {
                        kind: DefKind::Enum,
                        ..
                    }
                );
        }
        let Ty::Base { size, encoding, .. } = ty else {
            return false;
        };
        let Some((signed, bytes)) = integer(spelling) else {
            return false;
        };
        bytes == size
            && match encoding {
                Encoding::Signed | Encoding::SignedChar => signed,
                Encoding::Unsigned | Encoding::UnsignedChar => !signed,
                _ => false,
            }
    }

    fn step(&self, code: &str) -> Step {
        let code = code.trim();
        let mut step = Step {
            calls: calls(code),
            ..Step::default()
        };
        step.anywhere = !step.calls.is_empty()
            || code.contains("++")
            || code.contains("--")
            || ["new", "delete", "throw"]
                .iter()
                .any(|word| !mentions(code, word).is_empty());
        let places = assignments(code);
        let statement = code.strip_suffix(';').filter(|statement| {
            places.len() == 1
                && !statement.contains([';', '{', '}'])
                && !["if ", "for ", "while ", "switch ", "return ", "case "]
                    .iter()
                    .any(|word| statement.starts_with(word))
        });
        step.simple = statement.is_some() && !step.anywhere;
        for &at in &places {
            let left = code[..at]
                .trim_end_matches(['+', '-', '*', '/', '%', '&', '|', '^', '<', '>'])
                .trim_end();
            let left = match statement {
                Some(_) => left,
                None => left
                    .rsplit(['(', '{', ';', ',', ')', '=', '?', ':'])
                    .next()
                    .unwrap_or(left)
                    .trim(),
            };
            let name = declared(left).map_or(left, |(_, name)| name);
            if self.locals.contains_key(name) {
                step.assigned.push(name.to_owned());
                if let Some(statement) = statement
                    && code[..at].ends_with(' ')
                {
                    let value = statement[at + 1..].trim().to_owned();
                    step.whole = Some((name.to_owned(), value));
                }
                continue;
            }
            match statement.and_then(|_| self.member(left)) {
                Some(member) if !step.anywhere => {
                    let value = code[at + 1..code.len() - 1].trim();
                    let value =
                        (code[..at].ends_with(' ') && constant(value)).then(|| value.to_owned());
                    step.store = Some((member, value));
                }
                _ => step.anywhere = true,
            }
        }
        step
    }
}

/// What holds after a line of `step`, `before` before it, of the variable
/// `name`, which gets the value of `member` as the text `value`.
fn after(before: &Known, step: &Step, name: &str, value: &str, member: &Member) -> Known {
    let mut known = before.clone();
    if step.anywhere || step.assigned.contains(&member.root) {
        known.forget();
    }
    if let Some((stored, constant)) = &step.store {
        let apart = stored.root == member.root
            && (stored.offset + stored.size <= member.offset
                || member.offset + member.size <= stored.offset);
        if !apart {
            known.forget();
            if stored.root == member.root
                && (stored.offset, stored.size) == (member.offset, member.size)
            {
                known.member = constant.clone();
            }
        }
    }
    if let Some((_, given)) = step.whole.as_ref().filter(|(to, _)| to == name) {
        let loaded = given == value;
        known.same = loaded;
        known.variable = if loaded {
            known.member.clone()
        } else {
            Some(given.clone())
        };
    }
    known.settled()
}

/// Lets the uses of variables that mirror a member of a structure the debug
/// information describes name the member, in the text the edits make.
/// `references` are the parameters whose types are references, however the
/// declaration spells them: objects of the caller's. Returns the members the
/// text now reads more often than the code.
pub(super) fn read_in_place(
    context: &Context,
    lines: &[SourceLine],
    edits: &mut [Vec<LineEdit>],
    references: &[String],
) -> Vec<String> {
    let mut twice = Vec::new();
    let mut shown = calls::shown_texts(lines, edits);
    let Some(header) = guesses::declaration(&shown) else {
        return twice;
    };
    let callees = context.callees_shown(lines, edits, header + 1);
    let Some(end) = shown[header + 1..].iter().position(|line| line == "}") else {
        return twice;
    };
    let Some(order) = places::Lines::read(
        &shown.iter().map(String::as_str).collect::<Vec<_>>(),
        header,
    ) else {
        return twice;
    };
    let order = (order.next(), order.ends());
    let first = header + 1;
    let Some(mut codes) = (shown[first..first + end].iter())
        .map(|line| operand::code(line))
        .collect::<Option<Vec<String>>>()
    else {
        return twice;
    };
    // Something the text says in words has effects of its own.
    if codes.iter().any(|code| {
        ["try", "catch", "__try", "__except", "__finally", "asm"]
            .iter()
            .any(|word| !mentions(code, word).is_empty())
    }) {
        return twice;
    }
    // Other threads store what this function works on.
    let threads = codes.iter().any(|code| {
        ["_Interlocked", "__atomic_", "__sync_", "fence("]
            .iter()
            .any(|word| code.contains(word))
    });
    let mut body = Body {
        context,
        roots: HashMap::new(),
        locals: HashMap::new(),
        references: references.to_vec(),
        arrays: BTreeSet::new(),
        parameters: BTreeSet::new(),
    };
    body.declare(&shown[header], &codes, lines, first);
    let mut steps: Vec<Step> = codes.iter().map(|code| body.step(code)).collect();
    for (step, line) in steps.iter_mut().zip(&shown[first..]) {
        step.anywhere |= line.trim_start().starts_with("//");
    }
    let mut names: Vec<(String, String)> = Vec::new();
    for step in &steps {
        if let Some((name, value)) = &step.whole
            && !constant(value)
            && !threads
            && !names.iter().any(|(known, _)| known == name)
        {
            names.push((name.clone(), value.clone()));
        }
    }
    let mut changed = BTreeSet::new();
    for (name, path) in names {
        let Some((lines, more)) =
            mirrored(&body, &shown, first, &codes, &steps, order, &name, &path)
        else {
            continue;
        };
        let path = cast(&path).map_or(&*path, |(_, path)| path);
        if more && !twice.iter().any(|known| known == path) {
            twice.push(path.to_owned());
        }
        for (at, text) in lines {
            shown[first + at] = text;
            changed.insert(first + at);
        }
        for (at, code) in codes.iter_mut().enumerate() {
            if let Some(new) = operand::code(&shown[first + at]) {
                *code = new;
            }
        }
        steps = codes.iter().map(|code| body.step(code)).collect();
        for (step, line) in steps.iter_mut().zip(&shown[first..]) {
            step.anywhere |= line.trim_start().starts_with("//") && line.trim() != READ_IN_PLACE;
        }
    }
    // After the mirrors: what is left of a value is read where it was made.
    let mut lines_of: Vec<String> = shown.drain(first..).collect();
    let after = lines_of.split_off(codes.len());
    for at in (0..codes.len()).rev() {
        // The notes the quiet view leaves out it finds on their own line.
        if let Some(quiet) = crate::decompile::quiet::project(&lines[first + at], &lines_of[at])
            && let Some((to, text)) = once::folded(&body, &callees, &lines_of, &codes, at, &quiet)
            && let Some(code) = operand::code(&text)
        {
            lines_of[to] = text;
            codes[to] = code;
            READ_IN_PLACE.clone_into(&mut lines_of[at]);
            codes[at].clear();
            changed.extend([first + at, first + to]);
        }
    }
    shown.extend(lines_of);
    shown.extend(after);
    for at in changed {
        edits[at] = vec![LineEdit {
            start: 0,
            end: lines[at].text.len(),
            text: std::mem::take(&mut shown[at]),
            kind: "member",
            was: lines[at].text.clone(),
        }];
    }
    twice
}

/// The `// assumes:` clause of a text that reads `members` more often than
/// the code.
pub(super) fn unchanged_between(members: &[String]) -> Option<String> {
    let named = match members {
        [] => return None,
        [one] => one.clone(),
        [one, two] => format!("{one} or {two}"),
        [one, two, ..] => format!("{one}, {two} and others"),
    };
    Some(format!("no other thread changes {named} between two reads"))
}

impl Body<'_> {
    /// Reads the declarations of the text: the parameters of `header`, and
    /// what `codes` declare. `lines` is the stored text, whose names are the
    /// printer's and which writes every address taken as one.
    fn declare(&mut self, header: &str, codes: &[String], lines: &[SourceLine], first: usize) {
        let addressed = |name: &str| {
            let taken = |code: &str| {
                mentions(code, name)
                    .iter()
                    .any(|&at| code[..at].ends_with('&'))
            };
            codes.iter().any(|code| taken(code)) || lines.iter().any(|line| taken(&line.text))
        };
        let stored = |name: &str| {
            (lines.iter().skip(first)).any(|line| !mentions(&line.text, name).is_empty())
        };
        let mut found: Vec<(Option<String>, String, bool)> = Vec::new();
        // The stored header has the names the stored text has for them.
        let stored_header = (lines[..first].iter().rev())
            .find_map(|line| line.text.split_once(") {").map(|(head, _)| head));
        if let Some(stored) = stored_header
            && parameters(stored)
                .iter()
                .all(|piece| declared(piece).is_none_or(|(_, name)| !addressed(name)))
            && let Some(list) = header.strip_suffix(") {")
        {
            self.parameters = (parameters(list).iter())
                .filter_map(|piece| declared(piece))
                .map(|(_, name)| name.to_owned())
                .filter(|name| !self.references.contains(name) && !addressed(name))
                .collect();
        }
        if let Some(list) = header.strip_suffix(") {") {
            for piece in parameters(list) {
                if let Some((spelling, name)) = declared(piece)
                    && !self.references.iter().any(|known| known == name)
                {
                    found.push((Some(spelling.to_owned()), name.to_owned(), true));
                }
            }
        }
        for code in codes {
            for statement in code.trim().split_inclusive(';') {
                let Some(statement) = statement.trim().strip_suffix(';') else {
                    continue;
                };
                let left = statement.split(" = ").next().unwrap_or(statement);
                let own = !["extern ", "static "]
                    .iter()
                    .any(|word| left.starts_with(word));
                if let Some(object) = left.strip_prefix("extern ")
                    && let Some((array, _)) = object.split_once('[')
                    && let Some((_, name)) = declared(array)
                {
                    self.arrays.insert(name.to_owned());
                }
                let left = left.trim_start_matches("extern ");
                let several = pieces(left);
                let one = several.len() == 1;
                for piece in several {
                    if let Some((spelling, name)) = declared(piece) {
                        found.push((one.then(|| spelling.to_owned()), name.to_owned(), own));
                    } else if !one && identifier(piece.trim().trim_start_matches('*')) {
                        let name = piece.trim().trim_start_matches('*').to_owned();
                        found.push((None, name, own));
                    }
                }
            }
        }
        for (index, (spelling, name, own)) in found.iter().enumerate() {
            if found[..index].iter().any(|(_, other, _)| other == name) {
                continue;
            }
            let once = !found[index + 1..].iter().any(|(_, other, _)| other == name);
            let spelling = spelling.clone().filter(|_| once);
            if let Some(spelling) = &spelling
                && let Some(root) = root(spelling)
                // What a pointer that is no variable of the function's own
                // points to changes with it.
                && (*own || !root.pointer)
            {
                self.roots.insert(name.clone(), root);
            }
            if *own && stored(name) && !addressed(name) {
                self.locals.insert(name.clone(), spelling);
            }
        }
    }
}

/// The parameters `head` declares, a header up to the end of its list.
fn parameters(head: &str) -> Vec<&str> {
    let mut depth = 0i32;
    let open = head.bytes().rposition(|byte| {
        match byte {
            b')' => depth += 1,
            b'(' if depth == 0 => return true,
            b'(' => depth -= 1,
            _ => {}
        }
        false
    });
    open.map_or(Vec::new(), |open| pieces(&head[open + 1..]))
}

/// `struct list` and `struct list *`, a `volatile` one aside.
fn root(spelling: &str) -> Option<Root> {
    let spelling = spelling.strip_prefix("const ").unwrap_or(spelling);
    let (kind, name) = if let Some(name) = spelling.strip_prefix("struct ") {
        (DefKind::Struct, name)
    } else {
        (DefKind::Union, spelling.strip_prefix("union ")?)
    };
    let (name, pointer) = match name.strip_suffix('*') {
        Some(name) => (name.trim_end(), true),
        None => (name, false),
    };
    (!name.ends_with('*') && !name.contains("volatile")).then(|| Root {
        ty: Ty::Named {
            kind,
            name: name.to_owned(),
        },
        pointer,
    })
}

/// The lines of the body that change where the uses of the variable `name`
/// name the member `path`, `None` where they may not, and whether some way
/// through them then reads the member more often than the code.
#[allow(clippy::too_many_arguments)]
fn mirrored(
    body: &Body,
    shown: &[String],
    first: usize,
    codes: &[String],
    steps: &[Step],
    (next, ends): (&[Vec<usize>], &[bool]),
    name: &str,
    value: &str,
) -> Option<(Vec<(usize, String)>, bool)> {
    let number = name.strip_prefix('v')?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let spelling = body.locals.get(name)?.as_deref()?;
    let (converted, path) = match cast(value) {
        Some((to, path)) => (Some(to), path),
        None => (None, value),
    };
    let member = body.member(path)?;
    let bytes = |spelling: &str| integer(spelling).map(|(_, bytes)| u64::from(bytes));
    match converted {
        None => {
            if !body.alike(spelling, &member.ty) {
                return None;
            }
        }
        // Converted, the variable has the member's bits, perhaps below
        // others: enough where each use converts it to a type no wider than
        // the member.
        Some(to) => {
            let whole = matches!(
                body.context.strip(&member.ty),
                Ty::Base {
                    encoding: Encoding::Signed | Encoding::Unsigned,
                    ..
                }
            );
            if !whole || bytes(to)? < member.size || bytes(spelling)? < member.size {
                return None;
            }
        }
    }
    let mut given = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        if step.assigned.iter().any(|assigned| assigned == name) {
            let (_, new) = step.whole.as_ref()?;
            if new != value && !constant(new) {
                return None;
            }
            given.push(at);
        }
    }
    if given.len() < 2
        || (given.iter()).any(|&at| {
            (steps[at].whole.as_ref()).is_some_and(|(_, new)| new == value)
                && waits(body, codes, steps, next, at, name)
        })
    {
        return None;
    }
    // What holds before each line, by every way to it.
    let mut before: Vec<Option<Known>> = vec![None; codes.len()];
    *before.first_mut()? = Some(Known::default());
    let mut work = vec![0];
    while let Some(at) = work.pop() {
        let Some(known) = &before[at] else { continue };
        let known = after(known, &steps[at], name, value, &member);
        for &to in &next[at] {
            let met = match &before[to] {
                Some(old) => old.meet(&known),
                None => known.clone(),
            };
            if before[to].as_ref() != Some(&met) {
                before[to] = Some(met);
                work.push(to);
            }
        }
    }
    let unread = crate::decompile::unread_text::unread_assignments(shown, &body.references);
    let mut out = Vec::new();
    for (at, code) in codes.iter().enumerate() {
        let text = &shown[first + at];
        let places = mentions(code, name);
        // A note names it.
        if mentions(text, name).len() != places.len() {
            return None;
        }
        if places.is_empty() {
            continue;
        }
        let gone = text.len() - text.trim_start().len();
        if given.contains(&at) || unread.contains(&(first + at)) {
            // The value of one may read it: `v2 = f(v2)` is no such line.
            out.push((at, format!("{}{READ_IN_PLACE}", &text[..gone])));
            continue;
        }
        // A declaration of its own: nothing reads what it declares.
        if code
            .trim()
            .strip_suffix(';')
            .and_then(declared)
            .is_some_and(|(_, declared)| declared == name)
        {
            continue;
        }
        if !usable(
            before[at].as_ref()?,
            codes,
            steps,
            at,
            &places,
            name,
            value,
            &member,
        ) {
            return None;
        }
        let mut new = text.clone();
        for &place in places.iter().rev() {
            let mut from = place;
            if converted.is_some() {
                let open = code[..place].strip_suffix(')')?.rfind('(')?;
                let to = &code[open + 1..place - 1];
                if bytes(to)? > member.size {
                    return None;
                }
                if body.alike(to, &member.ty) {
                    from = open;
                }
            }
            new.replace_range(from..place + name.len(), path);
        }
        out.push((at, new));
    }
    if member.pointer
        && !(given.iter())
            .all(|&at| read_again(codes, (next, ends), at, &format!("{}->", member.root)))
    {
        return None;
    }
    let more = read_more(codes, steps, next, name, value);
    whole_blocks(codes, &out, shown, first).then_some((out, more))
}

/// Whether some way through the lines uses the variable `name` twice after
/// it got `value`, or once after it got a constant: read from the member,
/// the text then loads it where the code does not.
fn read_more(
    codes: &[String],
    steps: &[Step],
    next: &[Vec<usize>],
    name: &str,
    value: &str,
) -> bool {
    // The loads that may still be used, before each line.
    let mut left: Vec<Option<bool>> = vec![None; codes.len()];
    let mut work = vec![(0, false)];
    while let Some((at, one)) = work.pop() {
        // Fewer loads left are the worse case.
        if left[at].is_some_and(|known| known <= one) {
            continue;
        }
        left[at] = Some(one);
        let given = steps[at].whole.as_ref().filter(|(to, _)| to == name);
        let after = match given {
            Some((_, new)) => new == value,
            None => {
                let declaration = (codes[at].trim().strip_suffix(';').and_then(declared))
                    .is_some_and(|(_, declared)| declared == name);
                let uses = match declaration {
                    true => 0,
                    false => mentions(&codes[at], name).len(),
                };
                if uses > usize::from(one) {
                    return true;
                }
                one && uses == 0
            }
        };
        work.extend(next[at].iter().map(|&to| (to, after)));
    }
    false
}

/// Whether the load at line `at` is that of a loop that waits for another
/// thread's store: one that only tests the variable `name`, and stores
/// nothing itself.
fn waits(
    body: &Body,
    codes: &[String],
    steps: &[Step],
    next: &[Vec<usize>],
    at: usize,
    name: &str,
) -> bool {
    let from = |start: usize| {
        let mut seen = vec![false; codes.len()];
        let mut work = next[start].clone();
        while let Some(line) = work.pop() {
            if !std::mem::replace(&mut seen[line], true) {
                work.extend(&next[line]);
            }
        }
        seen
    };
    let ahead = from(at);
    if !ahead[at] {
        return false;
    }
    let mut tested = false;
    for line in (0..codes.len()).filter(|&line| ahead[line] && from(line)[at]) {
        let code = codes[line].trim().trim_start_matches("} ");
        let test = ["if ", "else if ", "while ", "for "]
            .iter()
            .any(|word| code.starts_with(word));
        let given = steps[line].assigned.iter().any(|to| to == name);
        let used = !mentions(code, name).is_empty();
        if used && !test && !given {
            return false;
        }
        tested |= used && test;
        if (assignments(code).iter()).any(|&to| {
            let left = code[..to].trim_end_matches(['+', '-', '*', '/', '&', '|', '^', ' ']);
            let left = declared(left).map_or(left, |(_, name)| name);
            !test && !body.locals.contains_key(left)
        }) {
            return false;
        }
    }
    tested
}

/// Whether each of the uses at `places` of line `at` reads what the member
/// then holds.
#[allow(clippy::too_many_arguments)]
fn usable(
    known: &Known,
    codes: &[String],
    steps: &[Step],
    at: usize,
    places: &[usize],
    name: &str,
    value: &str,
    member: &Member,
) -> bool {
    let (code, step) = (&codes[at], &steps[at]);
    if !known.same {
        return false;
    }
    // `list.data = list.data;` is no statement of the source.
    if (step.store.as_ref()).is_some_and(|(stored, _)| {
        stored.root == member.root
            && stored.offset < member.offset + member.size
            && member.offset < stored.offset + stored.size
    }) {
        return false;
    }
    match step.calls[..] {
        [] if step.simple => true,
        [] => after(known, step, name, value, member).same,
        // The arguments are there before the callee runs.
        [open] => {
            let indent = code.len() - code.trim_start().len();
            let open = indent + open;
            assignments(code).len() <= 1
                && !code.contains("++")
                && !code.contains("--")
                && operand::enclosing(code, open + 1, open + 1)
                    .ok()
                    .flatten()
                    .is_some_and(|(from, to)| {
                        from == open && places.iter().all(|&place| from < place && place < to)
                    })
        }
        _ => false,
    }
}

/// Whether every way on from line `at` that ends comes to a line that
/// certainly goes through the pointer (`through`, `p->`): the load at `at`
/// told that it may.
fn read_again(
    codes: &[String],
    (next, ends): (&[Vec<usize>], &[bool]),
    at: usize,
    through: &str,
) -> bool {
    let mut seen = vec![false; codes.len()];
    let mut work = next[at].clone();
    while let Some(at) = work.pop() {
        if std::mem::replace(&mut seen[at], true) {
            continue;
        }
        let code = &codes[at];
        if code.contains(through) && !["&&", "||", "?"].iter().any(|word| code.contains(word)) {
            continue;
        }
        if ends[at] || next[at].is_empty() {
            return false;
        }
        work.extend(&next[at]);
    }
    true
}

/// Whether no block and no label is left without a statement by the lines
/// `out` takes away.
fn whole_blocks(codes: &[String], out: &[(usize, String)], shown: &[String], first: usize) -> bool {
    let gone = |at: usize| {
        out.iter()
            .any(|(line, text)| *line == at && text.trim() == READ_IN_PLACE)
            || shown[first + at].trim() == READ_IN_PLACE
    };
    let left: Vec<&str> = (0..codes.len())
        .filter(|&at| !gone(at))
        .map(|at| codes[at].trim())
        .collect();
    !left
        .windows(2)
        .any(|pair| (pair[0].ends_with('{') || pair[0].ends_with(':')) && pair[1].starts_with('}'))
}
