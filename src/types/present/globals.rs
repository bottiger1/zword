//! The names and types the set gives the program's globals, where the text
//! has a placeholder for one: `g_140005000`, its address `&g_140005000`,
//! and a function's address passed as a value, `sub_140001000`.
//!
//! A place shown through a global's type is a member at its exact offset
//! and width ([`Context::global`]); any other keeps the placeholder. A
//! global only a public symbol names has no type: at its own address the
//! text keeps the type it has and takes the name.

use super::*;
use crate::types::layout::{ScaledStep, size_align};

/// What the set names at an address.
#[derive(Debug, Clone)]
pub(super) struct Named {
    name: String,
    /// The names the debug information gives the address, where it gives
    /// more than one: the linker merged them, and the code says not which.
    several: Option<u64>,
}

/// How a constant address is one of the object it lies in.
enum Stands {
    In,
    /// Or it is the end of the array of that name.
    OrEnd(String),
}

pub(super) type NameIndex = HashMap<u64, Named>;

/// The names of the set's globals and of the functions only public symbols
/// name, by address.
pub(super) struct Names {
    globals: NameIndex,
    functions: NameIndex,
    /// The names of several functions or variables: overloads, and statics
    /// of one name.
    shared: HashSet<String>,
}

/// Whether a public symbol's `name` is one the source gives a variable or
/// function, or one it decodes to: no mangled name that did not decode, and
/// none the compiler makes for a constant.
fn own_name(name: &str) -> bool {
    !name.starts_with(['?', '\u{7f}'])
        && ![
            "__real@",
            "__xmm@",
            "__ymm@",
            "__zmm@",
            "__imp_",
            "__IMPORT_",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

fn names(set: &AnnotationSet) -> Arc<Names> {
    set.memo("types.placed_names", || {
        let index = |kind: &str| {
            set.kind(kind)
                .filter_map(|(key, entry)| {
                    let address = annotations::parse_address_key(key)?;
                    let name = entry.value["name"].as_str().filter(|name| own_name(name))?;
                    let value = store::unpack(&entry.value);
                    Some((
                        address,
                        Named {
                            name: crate::ident::display(name).into_owned(),
                            several: value["names"].as_u64().filter(|names| *names > 1),
                        },
                    ))
                })
                .collect()
        };
        let (globals, functions): (NameIndex, NameIndex) =
            (index(store::GLOBAL), index(store::PUBLIC));
        let mut first: HashMap<String, u64> = HashMap::new();
        let mut shared = HashSet::new();
        let known = names_by_entry(set);
        let signatures = known
            .iter()
            .map(|(address, (name, _))| (*address, crate::ident::display(name).into_owned()));
        let placed = globals.iter().chain(&functions);
        let placed = placed.map(|(address, named)| (*address, named.name.clone()));
        for (address, name) in signatures.chain(placed) {
            match first.entry(name) {
                std::collections::hash_map::Entry::Occupied(known) => {
                    if *known.get() != address {
                        shared.insert(known.key().clone());
                    }
                }
                std::collections::hash_map::Entry::Vacant(place) => {
                    place.insert(address);
                }
            }
        }
        Names {
            globals,
            functions,
            shared,
        }
    })
}

/// The name a public symbol gives the function at `address`.
pub(super) fn public_function(set: &AnnotationSet, address: u64) -> Option<String> {
    let names = names(set);
    Some(names.functions.get(&address)?.name.clone())
}

/// Whether the variable of `length` bytes at `start` of `code` is declared or
/// assigned there, or stored in memory as it is.
fn given(code: &str, start: usize, length: usize) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let (before, after) = (&code[..start], &code[start + length..]);
    if before.ends_with(word) || after.starts_with(word) {
        return false;
    }
    let ahead = before.trim();
    if after.starts_with(" = ") {
        // `v = x`, `uint64_t v = x`, `uint8_t *v = x`; not `*v = x`.
        let spelled = ahead.trim_end_matches('*').trim_end();
        return ahead.is_empty()
            || !spelled.is_empty() && spelled.chars().all(|c| word(c) || c == ' ');
    }
    if !after.starts_with(';') {
        return false;
    }
    if let Some((place, mut value)) = ahead.split_once(" =") {
        while let Some((cast, rest)) =
            (value.trim_start().strip_prefix('(')).and_then(|value| value.split_once(')'))
        {
            if cast_size(cast).is_none() && !cast.ends_with('*') {
                return false;
            }
            value = rest;
        }
        let memory = place.starts_with("g_") || place.starts_with("*(") || place.contains("->");
        return value.trim().is_empty() && memory && !place.contains("rsp");
    }
    // `uint64_t v;`
    let spelled = ahead.trim_end_matches('*').trim_end();
    spelled != "return" && !spelled.is_empty() && spelled.chars().all(|c| word(c) || c == ' ')
}

/// `from..to` of `code` without the parentheses and conversions around it.
fn plain(code: &str, mut from: usize, mut to: usize) -> (usize, usize) {
    loop {
        to = from + code[from..to].trim_end().len();
        from = to - code[from..to].trim_start().len();
        if !code[from..to].starts_with('(') || !operand::operators(code, from, to).is_empty() {
            return (from, to);
        }
        let Ok(Some((open, close))) = operand::enclosing(code, from + 1, from + 1) else {
            return (from, to);
        };
        if open != from || close >= to {
            return (from, to);
        }
        let inside = &code[from + 1..close];
        if close + 1 == to {
            (from, to) = (from + 1, to - 1);
        } else if cast_size(inside).is_some() || inside.ends_with('*') {
            from = close + 1;
        } else {
            return (from, to);
        }
    }
}

/// The last word of `name`: what [`names_of`] has of it.
fn last_word(name: &str) -> &str {
    let name = name.trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    let start = name
        .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .map_or(0, |at| at + 1);
    &name[start..]
}

/// The address a placeholder or number spells: `g_140005000`,
/// `sub_140001000`, `0x140005000`.
fn spelled_addresses(text: &str) -> impl Iterator<Item = u64> {
    ["g_", "0x"].into_iter().flat_map(move |prefix| {
        text.match_indices(prefix).filter_map(move |(at, _)| {
            let rest = &text[at + prefix.len()..];
            let end = rest
                .find(|c: char| !c.is_ascii_hexdigit())
                .unwrap_or(rest.len());
            // Nothing is placed in the first bytes of an image.
            (end >= 4)
                .then(|| u64::from_str_radix(&rest[..end], 16).ok())
                .flatten()
        })
    })
}

/// A type and its declarators, as `*`, name and `[]`.
type Declaration<'a> = (&'a str, Vec<(&'a str, &'a str, &'a str)>);

/// The statements of a line of `extern` declarations.
fn declarations(code: &str) -> Option<Vec<Declaration<'_>>> {
    let code = code.trim();
    let mut out = Vec::new();
    for statement in code.strip_suffix(';')?.split(';') {
        let statement = statement.trim().strip_prefix("extern ")?;
        let first = statement.split(", ").next()?;
        let at = first.rfind(' ')? + 1;
        let ty = statement[..at].trim_end();
        let mut names = Vec::new();
        for name in statement[at..].split(", ") {
            let bare = name.trim_start_matches('*');
            let stars = &name[..name.len() - bare.len()];
            let (bare, array) = match bare.find('[') {
                Some(open) => bare.split_at(open),
                None => (bare, ""),
            };
            if bare.is_empty() || bare.contains([' ', '(', ')']) {
                return None;
            }
            names.push((stars, bare, array));
        }
        out.push((ty, names));
    }
    Some(out)
}

impl Context<'_> {
    /// The global whose bytes include `address`, and where it starts.
    pub(super) fn enclosing(&self, address: u64) -> Option<(u64, &GlobalEntry)> {
        let (&start, global) = self.globals.range(..=address).next_back()?;
        (address - start < global.size).then_some((start, global))
    }

    /// Gives two globals of one name the function uses, and one whose name
    /// is a parameter's, a variable's or a function's there, their address:
    /// `count@140005000`. A static local of a function inlined here may have
    /// the name of another.
    pub(super) fn plan_global_names(&mut self, lines: &[SourceLine]) {
        let index = names(self.set);
        if index.globals.is_empty() && self.globals.is_empty() {
            return;
        }
        if lines.iter().any(|line| line.text.contains("&g_")) {
            self.plan_addresses(lines);
        }
        let mut used: BTreeMap<u64, String> = BTreeMap::new();
        for address in lines.iter().flat_map(|line| {
            let tokens = line.tokens.iter().filter_map(|token| match token.entity {
                Some(EntityRef::Address { address }) if token.kind == TokenKind::Global => {
                    Some(address)
                }
                _ => None,
            });
            spelled_addresses(&line.text).chain(tokens)
        }) {
            let start = self.enclosing(address).map_or(address, |(start, _)| start);
            if used.contains_key(&start) || self.set.global_name(start).is_some() {
                continue;
            }
            if let Some(name) = self.name_at(start, &index) {
                used.insert(start, name);
            }
        }
        if used.is_empty() {
            return;
        }
        let mut others: HashSet<String> = HashSet::new();
        for line in lines {
            for token in &line.tokens {
                let at = token.start as usize;
                match (token.kind, token.entity) {
                    (TokenKind::Param | TokenKind::Local, _) => others.extend(
                        line.text
                            .get(at..at + usize::from(token.len))
                            .map(str::to_owned),
                    ),
                    (
                        TokenKind::Function | TokenKind::Import,
                        Some(EntityRef::Address { address }),
                    ) => others.extend(self.function_name(address)),
                    _ => {}
                }
            }
        }
        let named = self.vars.values().chain(self.slots.values());
        others.extend(named.filter_map(|var| {
            let name = var.name.as_deref()?;
            Some(crate::ident::display(name).into_owned())
        }));
        if let Some(entry) = self
            .set
            .get(store::SIGNATURE, &annotations::address_key(self.entry))
            && let Some(params) = store::unpack(&entry.value)["params"].as_array()
        {
            let names = params.iter().filter_map(|param| param["name"].as_str());
            others.extend(names.map(|name| crate::ident::display(name).into_owned()));
        }
        let mut count: HashMap<&str, usize> = HashMap::new();
        for name in used.values() {
            *count.entry(name).or_default() += 1;
        }
        self.apart = used
            .iter()
            .filter(|(_, name)| count[name.as_str()] > 1 || others.contains(*name))
            .map(|(start, name)| (*start, format!("{name}@{start:x}")))
            .collect();
    }

    fn name_at(&self, start: u64, index: &Names) -> Option<String> {
        match index.globals.get(&start) {
            Some(named) => Some(named.name.clone()),
            None => self.globals.get(&start)?.name.clone(),
        }
    }

    /// The name the text shows the global at `start` by, None where nothing
    /// names it.
    pub(super) fn global_label(&self, start: u64) -> Option<String> {
        if let Some(name) = self.set.global_name(start) {
            return Some(name.to_owned());
        }
        if let Some(name) = self.apart.get(&start) {
            return Some(name.clone());
        }
        let index = names(self.set);
        let name = self.name_at(start, &index)?;
        Some(match index.shared.contains(&name) {
            true => format!("{name}@{start:x}"),
            false => name,
        })
    }

    /// The name of the global at `address` of which the set has no type.
    pub(super) fn untyped_global(&self, address: u64) -> Option<String> {
        if self.enclosing(address).is_some() || self.set.global_name(address).is_some() {
            return None;
        }
        self.global_label(address)
    }

    /// The object at `address` in a global with a type: the text a sum
    /// starts with, the type there and how many bytes `address` is into it;
    /// whether the text is an array of the type.
    pub(super) fn global_object(&self, address: u64) -> Option<(String, Ty, i64, bool)> {
        let (start, global) = self.enclosing(address)?;
        let name = self.global_label(start)?;
        let offset = i64::try_from(address - start).ok()?;
        Some(match self.strip(&global.ty) {
            Ty::Array { of, .. } => (name, *of, offset, true),
            _ => (name, global.ty.clone(), offset, false),
        })
    }

    /// `&g_140005000` at `start` of `text` as the address of the global, or
    /// of its member that begins there.
    pub(super) fn global_address(
        &mut self,
        text: &str,
        original: &str,
        start: usize,
        address: u64,
    ) -> Option<LineEdit> {
        let placeholder = original.strip_prefix("&g_")?;
        if u64::from_str_radix(placeholder, 16) != Ok(address)
            || self.set.global_name(address).is_some()
        {
            return None;
        }
        // The classes layer names a vtable, with the subobject it is of.
        if self
            .global_label(address)
            .is_some_and(|name| name.ends_with("`vftable'") || name.contains("`vftable'@"))
        {
            return None;
        }
        let end = start + original.len();
        // An address the text counts from by its own element.
        let cast = text[..start].ends_with(')')
            && text[..start].rfind('(').is_some_and(|open| {
                let cast = &text[open + 1..start - 1];
                cast.ends_with('*') || cast_size(cast) == Some(8)
            });
        if !cast && pointer_use(text, start, end).is_some() {
            return None;
        }
        let either = match self.address_stands(text, start, end, address)? {
            Stands::In => String::new(),
            Stands::OrEnd(name) => format!(" /* or the end of {name} */"),
        };
        let shown = match self.enclosing(address) {
            Some((at, global)) if at == address => {
                let ty = global.ty.clone();
                self.note_type(&ty);
                let first = matches!(self.strip(&ty), Ty::Array { .. });
                let name = self.global_label(address)?;
                format!("&{name}{}", if first { "[0]" } else { "" })
            }
            Some(_) => {
                let (name, ty, offset, array) = self.global_object(address)?;
                // `&lines[3].ends[1]`: the element, then the place in it.
                let element = match array {
                    true => size_align(&ty, &self.abi, &self.resolvers)?.0,
                    false => 0,
                };
                let element = i64::try_from(element).ok()?;
                let first = offset.checked_div(element).unwrap_or(0);
                let within = offset - first * element;
                let (path, member) = self.scaled_member(&ty, within, &[], None, &[], &[])?;
                if self.is_bool(&member) {
                    return None;
                }
                let mut out = format!("&{name}");
                for (index, step) in path.iter().enumerate() {
                    match step {
                        ScaledStep::Index { at: 0, terms }
                            if index == 0 && !array && terms.is_empty() => {}
                        ScaledStep::Index { at, terms }
                            if (index > 0 || array) && terms.is_empty() =>
                        {
                            let at = if index == 0 { at + first } else { *at };
                            out.push_str(&format!("[{at}]"));
                        }
                        ScaledStep::Index { .. } => return None,
                        ScaledStep::Field(field) => {
                            out.push('.');
                            out.push_str(&crate::ident::display(field));
                        }
                    }
                }
                self.note_type(&ty);
                out
            }
            None => format!("&{}", self.untyped_global(address)?),
        };
        Some(LineEdit {
            start,
            end,
            text: shown + &either,
            kind: "global",
            was: original.to_owned(),
        })
    }

    /// Whether `[..]` at `open` of `text`, an index into elements of `bytes`
    /// bytes, stays in the `left` bytes of the object the array's name is
    /// the address in: another object may be meant by an index that does not
    /// (`b[i - 3]`, where the third element before `b` is in this one).
    fn element_within(&self, text: &str, open: usize, bytes: i64, left: i64) -> bool {
        let within = || {
            let code = operand::code(text)?;
            let (_, close) = operand::enclosing(&code, open + 1, open + 1).ok()??;
            let integer = |name: &str| crate::types::linear::Names::integer(self, name);
            let (least, most) = (self.ranges).limits(
                (text, self.source),
                open + 1,
                &code[open + 1..close],
                &integer,
            )?;
            Some(least >= 0 && most.checked_add(1)?.checked_mul(bytes)? <= left)
        };
        within().unwrap_or(false)
    }

    /// Notes what [`Context::address_stands`] asks of the function's text.
    fn plan_addresses(&mut self, lines: &[SourceLine]) {
        let Some(codes) = (lines.iter())
            .map(|line| operand::code(&line.text))
            .collect::<Option<Vec<String>>>()
        else {
            return;
        };
        let mut stepped: HashSet<String> = HashSet::new();
        let mut copies: Vec<(String, String)> = Vec::new();
        for code in &codes {
            for (name, (from, to), combined) in assignments(code) {
                let (from, to) = plain(code, from, to);
                let value = &code[from..to];
                if combined || !operand::operators(code, from, to).is_empty() {
                    stepped.insert(name.to_owned());
                } else if is_identifier(value) {
                    copies.push((name.to_owned(), value.to_owned()));
                }
            }
        }
        loop {
            let before = stepped.len();
            for (name, of) in &copies {
                if stepped.contains(of) {
                    stepped.insert(name.clone());
                }
            }
            if stepped.len() == before {
                break;
            }
        }
        self.stepped = stepped;
        self.codes = codes;
    }

    /// Whether the constant `address`, `start..end` of `text`, is one of the
    /// object it lies in. The compiler folds constants into addresses: one a
    /// value is added to may be `a - 12`, one a loop ends at may be behind
    /// the array, and both lie in some other object.
    ///
    /// It is one where the program reads or writes there, and where the
    /// address itself is what the program has: an argument, a result, a value
    /// in memory. Even then it may be the end of the array in front. None
    /// where it is not known to be one.
    fn address_stands(&self, text: &str, start: usize, end: usize, address: u64) -> Option<Stands> {
        let code = operand::code(text)?;
        let (mut from, mut to) = (start, end);
        let own = || Some(self.array_before(address));
        for _ in 0..32 {
            // The conversions of it.
            while let Some((open, spelled)) = operand::conversion(&code, from)
                && (cast_size(spelled).is_some() || spelled.ends_with('*'))
            {
                if code[..open].ends_with('*') && spelled.ends_with('*') {
                    // `*(uint32_t*)&g`: read or written there.
                    let bytes = fields::spelling_bytes(spelled.strip_suffix('*')?.trim_end())?;
                    let last = address.checked_add(bytes.max(1) - 1)?;
                    let first = self.enclosing(address)?.0;
                    return (self.enclosing(last)?.0 == first).then_some(Stands::In);
                }
                from = open;
            }
            if code[..from].ends_with(['!', '~', '-', '*', '&'])
                || code[to..].starts_with(['[', '.'])
                || code[to..].starts_with("->")
            {
                return None;
            }
            let around = operand::enclosing(&code, from, to).ok()?;
            let (first, last) = around.map_or((0, code.len()), |(open, close)| (open + 1, close));
            let operators = operand::operators(&code, first, last);
            let before = operators.iter().rfind(|operator| operator.end() <= from);
            let after = operators.iter().find(|operator| operator.at >= to);
            let next = [before, after]
                .into_iter()
                .flatten()
                .max_by_key(|operator| operator.precedence());
            match next {
                Some(operator) if operator.precedence() == operand::CONDITION => {
                    if after.is_some_and(|after| after.text == "?") {
                        return own();
                    }
                    // An arm: what is done with the whole.
                    let looser = |one: &&operand::Operator| one.precedence() < operand::CONDITION;
                    (from, to) = (
                        (operators.iter().filter(looser))
                            .rfind(|one| one.end() <= from)
                            .map_or(first, |one| one.end()),
                        (operators.iter().filter(looser))
                            .find(|one| one.at >= to)
                            .map_or(last, |one| one.at),
                    );
                    from += code[from..to].len() - code[from..to].trim_start().len();
                    if code[from..to].starts_with("return ") {
                        from += "return ".len();
                    }
                    to = from + code[from..to].trim_end_matches([';', ' ']).len();
                }
                Some(operator)
                    if operator.precedence() > operand::EQUALITY.max(operand::RELATION) =>
                {
                    return None;
                }
                Some(operator)
                    if matches!(operator.precedence(), operand::EQUALITY | operand::RELATION) =>
                {
                    // Where a loop ends is no place of an object.
                    let (left, right) = match operator.at >= to {
                        true => (to, last),
                        false => (first, from),
                    };
                    let steps = names_of(&code[left..right])
                        .into_iter()
                        .any(|name| self.stepped.contains(name));
                    return if steps { None } else { own() };
                }
                Some(operator)
                    if matches!(operator.precedence(), operand::BOTH | operand::EITHER) =>
                {
                    return own();
                }
                Some(operator) if operator.precedence() == operand::ASSIGN => {
                    if operator.at >= to || operator.text != "=" {
                        return None;
                    }
                    let place = code[first..operator.at].trim();
                    return self.given_to(place, address);
                }
                Some(operator) if operator.precedence() != operand::COMMA => return None,
                _ => {
                    let Some((open, close)) = around else {
                        // `return &g;`
                        let before = code[..from].trim_end();
                        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
                        return match &before[before.trim_end_matches(word).len()..] {
                            // What a register is left with, which may be the
                            // number a sum elsewhere starts from.
                            "return" if text[..start].contains("/*?*/") => {
                                let named = &text[start..end];
                                let stands = |code: &String| {
                                    code.match_indices(named).all(|(at, _)| {
                                        let end = at + named.len();
                                        self.address_stands(code, at, end, address).is_some()
                                    })
                                };
                                if self.codes.iter().all(stands) {
                                    own()
                                } else {
                                    None
                                }
                            }
                            "return" => own(),
                            _ => None,
                        };
                    };
                    let called = code[..open].ends_with(|last: char| {
                        last.is_ascii_alphanumeric() || "_)>'".contains(last)
                    });
                    if code[open..].starts_with('[') {
                        return None;
                    }
                    if called || next.is_some() {
                        return own();
                    }
                    let word = code[..open].trim_end();
                    if ["if", "while", "switch"]
                        .iter()
                        .any(|one| word.ends_with(one))
                    {
                        return own();
                    }
                    (from, to) = (open, close + 1);
                }
            }
        }
        None
    }

    /// `address` as one of the object it lies in, or the end of the array
    /// that ends there: one past its end is an address of an array.
    fn array_before(&self, address: u64) -> Stands {
        let ends = (self.globals.range(..address).next_back()).filter(|(start, global)| {
            global.size == global.whole
                && address - **start == global.size
                && matches!(self.strip(&global.ty), Ty::Array { .. })
        });
        match ends.and_then(|(start, _)| self.global_label(*start)) {
            Some(name) if !name.contains('`') => Stands::OrEnd(name),
            _ => Stands::In,
        }
    }

    /// Whether the constant `address` given to `place` is one of the object
    /// it lies in ([`Context::address_stands`]): in memory it is a value of
    /// the program's, in a variable it may be the start of a sum.
    fn given_to(&self, place: &str, address: u64) -> Option<Stands> {
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let name = &place[place.trim_end_matches(word).len()..];
        let before = &place[..place.len() - name.len()];
        let variable = is_identifier(name)
            && !name.starts_with("g_")
            && !before.ends_with(['.', '>'])
            && (before.is_empty() || before.ends_with([' ', '*']))
            && !before.trim_start().starts_with('*');
        let spilled = place.contains("rsp");
        if !variable {
            // The compiler may keep a sum in the frame.
            let again = |code: &&String| {
                (code.trim().strip_prefix(place)).is_some_and(|rest| rest.starts_with(" = "))
            };
            if spilled && self.codes.iter().filter(again).count() > 1 {
                return None;
            }
            return Some(self.array_before(address));
        }
        if self.stepped.contains(name) {
            return None;
        }
        let (touched, uses, known) = self.uses_through(name, &self.codes);
        let given: usize = (self.codes.iter())
            .map(|code| (code.match_indices(name)).filter(|(at, _)| given(code, *at, name.len())))
            .map(Iterator::count)
            .sum();
        if uses != known + given {
            return None;
        }
        if touched.is_empty() {
            return Some(self.array_before(address));
        }
        let (start, global) = self.enclosing(address)?;
        let into = i64::try_from(address - start).ok()?;
        let within = touched.iter().all(|touched| {
            let first = into.checked_add(touched.delta);
            first.is_some_and(|first| {
                first >= 0
                    && (first.checked_add_unsigned(touched.size))
                        .is_some_and(|end| end <= global.size as i64)
            })
        });
        within.then_some(Stands::In)
    }

    /// `g_140005000[i]`, an element of an array the text declares: of the
    /// global with a type there, through the element type the text gives it.
    pub(super) fn global_element(
        &mut self,
        text: &str,
        original: &str,
        start: usize,
        address: u64,
    ) -> Option<LineEdit> {
        if original
            .strip_prefix("g_")
            .map(|hex| u64::from_str_radix(hex, 16))
            != Some(Ok(address))
        {
            return None;
        }
        let end = start + original.len();
        let element = self.spellings.get(original)?.strip_suffix("[]")?.to_owned();
        if !text[end..].starts_with('[') || declarator(text, start, end) {
            return None;
        }
        let bytes = fields::spelling_bytes(&element)?;
        let (at, global) = self.enclosing(address)?;
        let left = i64::try_from(global.size - (address - at)).ok()?;
        if !self.element_within(text, end, i64::try_from(bytes).ok()?, left) {
            return None;
        }
        let ty = global.ty.clone();
        let name = self.global_label(address).filter(|_| at == address)?;
        self.note_type(&ty);
        let same = match self.strip(&ty) {
            Ty::Array { of, .. } => match self.strip(&of) {
                Ty::Base { encoding, size, .. } => {
                    u64::from(size) == bytes
                        && match encoding {
                            Encoding::Unsigned | Encoding::UnsignedChar => {
                                element.starts_with("uint")
                            }
                            Encoding::Signed | Encoding::SignedChar => element.starts_with("int"),
                            Encoding::Float => matches!(element.as_str(), "float" | "double"),
                            _ => false,
                        }
                }
                _ => false,
            },
            _ => false,
        };
        Some(LineEdit {
            start,
            end,
            text: if same {
                name
            } else {
                format!("(({element}*)&{name})")
            },
            kind: "global",
            was: original.to_owned(),
        })
    }

    /// A function's address as a value, `sub_140001000`, by the name the set
    /// gives the function.
    pub(super) fn function_value(
        &self,
        original: &str,
        start: usize,
        address: u64,
    ) -> Option<LineEdit> {
        if original
            .strip_prefix("sub_")
            .map(|hex| u64::from_str_radix(hex, 16))
            != Some(Ok(address))
        {
            return None;
        }
        // As a value it is only told from another function by its name: of
        // two overloads each has its address.
        let mut name = self.function_name(address)?;
        if names(self.set).shared.contains(&name) {
            name = format!("{name}@{address:x}");
        }
        self.function_values.borrow_mut().insert(address);
        Some(LineEdit {
            start,
            end: start + original.len(),
            text: name,
            kind: "function_name",
            was: original.to_owned(),
        })
    }

    /// The clauses for the names shown that are one of several the debug
    /// information gives a place.
    pub(super) fn merged_names(
        &self,
        lines: &[SourceLine],
        edits: &[Vec<LineEdit>],
    ) -> Vec<String> {
        let index = names(self.set);
        let mut merged: BTreeMap<u64, (String, u64)> = BTreeMap::new();
        for edit in edits.iter().flatten() {
            if edit.kind == "global" {
                for address in spelled_addresses(&edit.was) {
                    let start = self.enclosing(address).map_or(address, |(start, _)| start);
                    if let Some(names) = index.globals.get(&start).and_then(|named| named.several)
                        && let Some(name) = self.global_label(start)
                        && edit.text.contains(&name)
                    {
                        merged.insert(start, (name, names));
                    }
                }
            }
        }
        let values = self.function_values.borrow();
        let called = lines.iter().zip(edits).flat_map(|(line, edits)| {
            line.tokens
                .iter()
                .filter(|token| {
                    // `(uint64_t)sub_1000` is one token.
                    let at = token.start as usize;
                    let token = at..at + usize::from(token.len);
                    edits
                        .iter()
                        .any(|edit| edit.kind == "function_name" && token.contains(&edit.start))
                })
                .filter_map(|token| match token.entity {
                    Some(EntityRef::Address { address }) => Some(address),
                    _ => None,
                })
        });
        for address in called {
            let public = index
                .functions
                .get(&address)
                .and_then(|named| named.several);
            let folded = || {
                let key = annotations::address_key(address);
                store::unpack(&self.set.get(store::SIGNATURE, &key)?.value)["folded"].as_u64()
            };
            let several = match values.contains(&address) {
                true => public.or_else(folded),
                false => public,
            };
            if let Some(names) = several
                && let Some(name) = self.function_name(address)
            {
                merged.insert(address, (name, names));
            }
        }
        merged
            .into_iter()
            .map(|(address, (name, names))| {
                format!(
                    "{name} is one of the {names} names the debug information gives 0x{address:x}"
                )
            })
            .collect()
    }

    /// The `extern` lines of `lines`, the whole text of the function, for
    /// what the text under `edits` names: the globals shown through their
    /// types declared once each with the type, the placeholders still used
    /// as they were. By the line's place; empty for a line with nothing left
    /// to declare.
    pub(super) fn extern_lines(
        &mut self,
        lines: &[SourceLine],
        edits: &[Vec<LineEdit>],
    ) -> HashMap<usize, String> {
        let mut out = HashMap::new();
        let external = |line: &SourceLine| line.text.trim_start().starts_with("extern ");
        let named = |address: u64, index: &Names| {
            self.enclosing(address).is_some() || index.globals.contains_key(&address)
        };
        let index = names(self.set);
        if !lines.iter().any(|line| {
            external(line) && spelled_addresses(&line.text).any(|address| named(address, &index))
        }) {
            return out;
        }
        let mut words: HashSet<String> = HashSet::new();
        for (line, edits) in lines.iter().zip(edits) {
            if external(line) || line.text.starts_with("//") {
                continue;
            }
            let text = match edits.is_empty() {
                true => std::borrow::Cow::Borrowed(line.text.as_str()),
                false => std::borrow::Cow::Owned(edited_line(line, edits)),
            };
            let code = operand::code(&text).unwrap_or_else(|| text.to_string());
            words.extend(names_of(&code).into_iter().map(str::to_owned));
        }
        let mut declared: BTreeSet<u64> = BTreeSet::new();
        for (at, line) in lines.iter().enumerate() {
            if !external(line) {
                continue;
            }
            let Some(statements) = declarations(&line.text) else {
                continue;
            };
            let mut shown: Vec<String> = Vec::new();
            let mut objects: Vec<String> = Vec::new();
            let mut changed = false;
            for (ty, names) in statements {
                let mut kept = Vec::new();
                for (stars, name, array) in names {
                    let address = match name.strip_prefix("g_") {
                        Some(hex) => u64::from_str_radix(hex, 16).ok(),
                        None => None,
                    };
                    let place = address.and_then(|address| {
                        let (start, global) = self.enclosing(address)?;
                        Some((start, global.ty.clone(), self.global_label(start)?))
                    });
                    let raw = words.contains(name);
                    match (address, place) {
                        (_, Some((start, ty, label))) if words.contains(last_word(&label)) => {
                            changed = true;
                            if declared.insert(start) {
                                self.note_type(&ty);
                                objects.push(format!("extern {};", c::render(&ty, &label)));
                            }
                            if raw {
                                kept.push(format!("{stars}{name}{array}"));
                            }
                        }
                        (Some(address), None) if !raw && self.untyped_global(address).is_some() => {
                            changed = true;
                            let label = self.untyped_global(address).unwrap_or_default();
                            kept.push(format!("{stars}{label}{array}"));
                        }
                        _ => kept.push(format!("{stars}{name}{array}")),
                    }
                }
                if !kept.is_empty() {
                    shown.push(format!("extern {ty} {};", kept.join(", ")));
                }
            }
            if changed {
                shown.append(&mut objects);
                let lead = line.text.len() - line.text.trim_start().len();
                let text = match shown.is_empty() {
                    true => String::new(),
                    false => format!("{}{}", &line.text[..lead], shown.join(" ")),
                };
                out.insert(at, text);
            }
        }
        out
    }
}
