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
    /// The function whose static local it is, and its entry.
    owner: Option<(String, u64)>,
}

/// The names one text has for globals and functions: an identifier each, no
/// two alike.
#[derive(Default)]
pub(super) struct Labels {
    given: BTreeMap<u64, String>,
    /// What else the text names.
    others: HashSet<String>,
}

impl Labels {
    /// Gives the object at `start` its `name`, or that with a number where
    /// the text has it for something else.
    fn give(&mut self, start: u64, name: &str, index: &Names) -> String {
        if let Some(label) = self.given.get(&start) {
            return label.clone();
        }
        let label = std::iter::once(name.to_owned())
            .chain((2u32..).map(|number| format!("{name}_{number}")))
            .find(|label| {
                !self.others.contains(label)
                    && !self.given.values().any(|given| given == label)
                    // Given back to zword it must not be another's name.
                    && (label == name || !index.numbered.contains(&label.to_lowercase()))
            })
            .unwrap_or_default();
        self.given.insert(start, label.clone());
        label
    }
}

/// How the whole text of a function names globals and functions, for a page
/// of it.
#[derive(Clone, Default)]
pub(super) struct Naming {
    labels: BTreeMap<u64, String>,
    /// What the `extern` lines read as.
    externs: HashMap<String, String>,
    /// What stands behind a line, by its text and place in the code.
    notes: HashMap<(String, Option<u64>), String>,
    /// The text has the address of data whose size is not known as a value.
    pub(super) unsized_data: bool,
    /// The names [`Context::name_parked`] gave, by variable.
    pub(super) parked: BTreeMap<String, String>,
    /// What lines read as with the conversions of their integers
    /// ([`Context::settle_signs`]).
    pub(super) signs: HashMap<String, String>,
    /// The lines whose calls keep the order of the registers
    /// ([`Context::order_arguments`]).
    pub(super) undecided: HashSet<String>,
}

impl Naming {
    /// Adds the edits of the `extern` lines and the notes to `edits`.
    pub(super) fn apply(&self, lines: &[SourceLine], edits: &mut [Vec<LineEdit>]) {
        if self.externs.is_empty() && self.notes.is_empty() {
            return;
        }
        let mut noted = HashSet::new();
        for (line, edits) in lines.iter().zip(edits) {
            if let Some(shown) = self.externs.get(&line.text) {
                *edits = vec![LineEdit {
                    start: 0,
                    end: line.text.len(),
                    text: shown.clone(),
                    kind: "declaration",
                    was: line.text.clone(),
                }];
                continue;
            }
            if self.notes.is_empty() {
                continue;
            }
            let place = place_of_line(line);
            if let Some(note) = self.notes.get(&place)
                && noted.insert(place)
            {
                let end = line.text.trim_end().len();
                edits.push(LineEdit {
                    start: end,
                    end,
                    text: format!(" /* {note} */"),
                    kind: "note",
                    was: String::new(),
                });
            }
        }
    }
}

fn place_of_line(line: &SourceLine) -> (String, Option<u64>) {
    let address = line.source.as_ref().map(|source| source.address);
    (line.text.clone(), address)
}

/// Where `text` has `name`, not as a part of another.
fn places_of<'t>(text: &'t str, name: &'t str) -> impl Iterator<Item = usize> + 't {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name)
        .map(|(at, _)| at)
        .filter(move |at| {
            !text[..*at].ends_with(|c| word(c) || matches!(c, ':' | '.' | '>'))
                && !text[at + name.len()..].starts_with(|c| word(c) || c == ':')
        })
}

/// The words of `text` that end in a number, as `count_2`.
fn numbered_words(text: &str) -> impl Iterator<Item = &str> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.split(move |c| !word(c)).filter(|name| numbered(name))
}

fn numbered(name: &str) -> bool {
    let bare = name.trim_end_matches(|c: char| c.is_ascii_digit());
    bare.len() < name.len() && bare.ends_with('_')
}

/// How a constant address is one of the object it lies in.
enum Stands {
    In,
    /// Or it is the end of the object of this name, which the text has too.
    OrEnd(String),
    /// Or it is the end of the object of this name, which the text has not.
    AtEnd(String),
}

pub(super) type NameIndex = HashMap<u64, Named>;

/// The names of the set's globals and of the functions only public symbols
/// name, by address.
pub(super) struct Names {
    globals: NameIndex,
    functions: NameIndex,
    /// The names of several functions or variables, and where each is:
    /// overloads, and statics of one name.
    shared: HashMap<String, Vec<u64>>,
    /// The names of templates of which the image has an instance.
    templates: HashSet<String>,
    /// The names that end in a number, in lower case: the lookup of a name
    /// may ignore its case.
    numbered: HashSet<String>,
    /// Debug information that lists every variable of the program gave them:
    /// see [`names_every`].
    every: bool,
    /// See [`short_literal`].
    literals: HashMap<u64, u64>,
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

pub(super) fn names(set: &AnnotationSet) -> Arc<Names> {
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
                            name: store::in_text::shown(set, name),
                            several: value["names"].as_u64().filter(|names| *names > 1),
                            owner: (value["static_of"]["address"].as_str())
                                .and_then(annotations::parse_address_key)
                                .and_then(|entry| {
                                    let name = value["static_of"]["name"].as_str()?;
                                    Some((store::in_text::shown(set, name), entry))
                                }),
                        },
                    ))
                })
                .collect()
        };
        let (globals, functions): (NameIndex, NameIndex) =
            (index(store::GLOBAL), index(store::PUBLIC));
        let known = names_by_entry(set);
        let signatures = known
            .iter()
            .map(|(address, (name, _))| (*address, store::in_text::shown(set, name)));
        let placed = globals.iter().chain(&functions);
        let placed = placed.map(|(address, named)| (*address, named.name.clone()));
        let mut all: Vec<(String, u64)> = signatures
            .chain(placed)
            .map(|(address, name)| (name, address))
            .collect();
        all.sort_unstable();
        all.dedup();
        let shared = all
            .chunk_by(|one, other| one.0 == other.0)
            .filter(|places| places.len() > 1)
            .map(|places| {
                let addresses = places.iter().map(|(_, address)| *address);
                (places[0].0.clone(), addresses.collect())
            })
            .collect();
        let templates = (all.iter())
            .filter_map(|(name, _)| template_of(name).map(str::to_owned))
            .collect();
        let numbered = all
            .iter()
            .filter(|(name, _)| numbered(name))
            .map(|(name, _)| name.to_lowercase())
            .collect();
        let debug = |kind| {
            set.kind(kind)
                .any(|(_, entry)| store::unpack(&entry.value)["source"] == store::DEBUG_INFO)
        };
        let every = set
            .kind(store::DEBUG_FILE)
            .any(|(_, entry)| store::unpack(&entry.value)["format"] == "pdb")
            && debug(store::GLOBAL)
            && debug(store::STRUCT);
        Names {
            every,
            literals: store::short_literals(set),
            globals,
            functions,
            shared,
            templates,
            numbered,
        }
    })
}

/// The template `name` is an instance of: `list<int>::add` of
/// `list<int>::add<long>`.
fn template_of(name: &str) -> Option<&str> {
    let mut depth = 0;
    let open = name
        .ends_with('>')
        .then(|| {
            name.char_indices().rev().find(|&(_, c)| {
                depth += i32::from(c == '>') - i32::from(c == '<');
                depth == 0
            })
        })??
        .0;
    let name = name[..open].trim_end();
    (!name.is_empty() && !name.ends_with("operator")).then_some(name)
}

/// Whether the function at `address` is an instance of a template, or has
/// the name of one.
pub(super) fn is_template(set: &AnnotationSet, address: u64) -> bool {
    let known = names_by_entry(set);
    let names = names(set);
    let name = match (known.get(&address), names.functions.get(&address)) {
        (Some((name, _)), _) => store::in_text::shown(set, name),
        (None, Some(named)) => named.name.clone(),
        (None, None) => return false,
    };
    template_of(&name).is_some() || names.templates.contains(&name)
}

/// Whether the set names a variable at `address`.
pub(super) fn is_variable(set: &AnnotationSet, address: u64) -> bool {
    names(set).globals.contains_key(&address)
}

/// Where the functions of `name` are, if there are several.
pub(super) fn all_named(set: &AnnotationSet, name: &str) -> Vec<u64> {
    names(set).shared.get(name).cloned().unwrap_or_default()
}

/// Where the other functions and variables are that have the name of the
/// function at `address`: overloads, and statics of other files.
pub(super) fn namesakes(set: &AnnotationSet, address: u64) -> Vec<u64> {
    let known = names_by_entry(set);
    let names = names(set);
    let name = match (known.get(&address), names.functions.get(&address)) {
        (Some((name, _)), _) => store::in_text::shown(set, name),
        (None, Some(named)) => named.name.clone(),
        (None, None) => return Vec::new(),
    };
    let places = names.shared.get(name.as_str());
    let others = places.into_iter().flatten().copied();
    others.filter(|other| *other != address).collect()
}

/// What a text says that has `&name` of data only a public symbol names.
pub(super) const UNSIZED_DATA: &str = "sizes of data are not known (public symbols only): \
     &name may also be the end of the object before it";

/// The bytes, its NUL with them, of the literal of one character of `char` or
/// none that starts at `address`, where a PDB has its symbol.
pub(super) fn short_literal(set: &AnnotationSet, address: u64) -> Option<u64> {
    names(set).literals.get(&address).copied()
}

/// Whether the set names every variable of the program, those of a file or a
/// function too, so that data it does not name is a literal's: a PDB gave its
/// globals, and its structures. Those are stored last, so no bound left out
/// a global.
pub(super) fn names_every(set: &AnnotationSet) -> bool {
    names(set).every
}

/// Whether the image has something called `name`, which ends in a number.
pub(super) fn has_numbered(set: &AnnotationSet, name: &str) -> bool {
    names(set).numbered.contains(&name.to_lowercase())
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

/// `text` for a comment.
fn comment(text: &str) -> String {
    let text = text.replace("*/", "* /").replace("/*", "/ *");
    match text.char_indices().nth(MAX_NOTE) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}

/// The most characters of a comment on a name.
const MAX_NOTE: usize = 240;

/// `note` as the comment behind a name.
fn noted(note: Option<String>) -> String {
    note.map_or_else(String::new, |note| format!(" /* {note} */"))
}

/// The last word of `name`: what [`names_of`] has of it.
fn last_word(name: &str) -> &str {
    let name = name.trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    let start = crate::ident::after_last(name, |c: char| !c.is_ascii_alphanumeric() && c != '_');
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

    /// Gives every function and global the text names a name of its own, an
    /// identifier: the source's, and with a number (`count_2`) where the
    /// text has two of one name, or a parameter, variable or function is
    /// called so. The function's own name and its own static locals come
    /// first. `whole` has the names of the whole function for a page of it.
    pub(super) fn plan_global_names(&mut self, lines: &[SourceLine], whole: &Naming) {
        let index = names(self.set);
        let mut labels = Labels::default();
        let mut words: HashSet<&str> = (lines.iter())
            .flat_map(|line| numbered_words(&line.text))
            .collect();
        let mut called: BTreeSet<u64> = BTreeSet::new();
        for line in lines {
            for token in &line.tokens {
                if let (
                    TokenKind::Function | TokenKind::Import | TokenKind::Global,
                    Some(EntityRef::Address { address }),
                ) = (token.kind, token.entity)
                {
                    let at = token.start as usize;
                    let text = line.text.get(at..at + usize::from(token.len));
                    if token.kind == TokenKind::Global
                        && !text.is_some_and(|text| text.contains("sub_"))
                    {
                        continue;
                    }
                    if self.function_name(address).is_some() {
                        called.insert(address);
                    } else {
                        labels.others.extend(text.map(str::to_owned));
                    }
                }
            }
        }
        labels.given = whole.labels.clone();
        // The image's symbols are in the text already: `step_2` of a function
        // called so is that function, not another thing of its name.
        for address in std::iter::once(&self.entry).chain(&called) {
            if let Some(name) = self.function_name(*address) {
                words.remove(name.as_str());
            }
        }
        words.retain(|word| !labels.others.contains(*word));
        labels
            .others
            .extend(words.iter().map(|word| (*word).to_owned()));
        for address in std::iter::once(self.entry).chain(called) {
            if let Some(name) = self.function_name(address) {
                labels.give(address, &name, &index);
            }
        }
        if index.globals.is_empty() && self.globals.is_empty() {
            self.labels = labels.into();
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
            self.used.insert(start);
            if used.contains_key(&start) {
                continue;
            }
            if let Some(name) = self.set.global_name(start) {
                labels.others.insert(name.to_owned());
            } else if let Some(name) = self.name_at(start, &index) {
                if words.contains(name.as_str()) {
                    labels.others.remove(&name);
                }
                used.insert(start, name);
            }
        }
        for line in lines {
            for token in &line.tokens {
                let at = token.start as usize;
                if matches!(token.kind, TokenKind::Param | TokenKind::Local)
                    && let Some(name) = line.text.get(at..at + usize::from(token.len))
                    && !labels.others.contains(name)
                {
                    labels.others.insert(name.to_owned());
                }
            }
        }
        // The names the variables are shown by: `plan_names` may have given
        // one a number for a global's sake.
        let display = |name: &str| store::in_text::shown(self.set, name);
        let moved: HashSet<String> = (self.parameter_names.keys())
            .map(|register| display(&self.stated_name(register)))
            .collect();
        let variables = self.vars.keys().map(|register| self.display(register));
        let slots = (self.slots.iter()).filter_map(|(offset, var)| self.shown_slot(*offset, var));
        labels
            .others
            .extend(variables.chain(slots).map(|name| display(&name)));
        if let Some(entry) = self
            .set
            .get(store::SIGNATURE, &annotations::address_key(self.entry))
            && let Some(params) = store::unpack(&entry.value)["params"].as_array()
        {
            let names = params.iter().filter_map(|param| param["name"].as_str());
            let names = names.map(display).filter(|name| !moved.contains(name));
            labels.others.extend(names);
        }
        let own = |start: &u64| self.owner(*start, &index) != Some(self.entry);
        let mut order: Vec<(&u64, &String)> = used.iter().collect();
        order.sort_by_key(|(start, _)| own(start));
        for (start, name) in order {
            labels.give(*start, name, &index);
        }
        self.labels = labels.into();
    }

    /// The entry of the function whose static local is at `start`.
    fn owner(&self, start: u64, index: &Names) -> Option<u64> {
        Some(index.globals.get(&start)?.owner.as_ref()?.1)
    }

    /// The name the text shows the function at `address` by.
    pub(super) fn function_label(&self, address: u64) -> Option<String> {
        let name = self.function_name(address)?;
        let index = names(self.set);
        Some(self.labels.borrow_mut().give(address, &name, &index))
    }

    /// Takes the number from a global's name where the text, now it is
    /// known, does not show what had the plain name.
    pub(super) fn settle_names(&self, edits: &mut [Vec<LineEdit>]) {
        let index = names(self.set);
        let mut labels = self.labels.borrow_mut();
        let mut apart: Vec<(u64, String, String)> = (labels.given.iter())
            .filter_map(|(start, label)| {
                let name = self.name_at(*start, &index)?;
                (*label != name && !labels.others.contains(&name))
                    .then(|| (*start, label.clone(), name))
            })
            .collect();
        apart.sort_by_key(|(start, ..)| self.owner(*start, &index) != Some(self.entry));
        for (start, label, name) in apart {
            let shown = |label: &str| {
                (edits.iter().flatten()).any(|edit| places_of(&edit.text, label).next().is_some())
            };
            let holder = (labels.given.iter()).find(|(_, other)| **other == name);
            let Some(holder) = holder.map(|(holder, _)| *holder) else {
                continue;
            };
            if self.name_at(holder, &index).is_none() || shown(&name) || !shown(&label) {
                continue;
            }
            labels.given.insert(holder, label.clone());
            labels.given.insert(start, name.clone());
            for edit in edits.iter_mut().flatten() {
                let places: Vec<usize> = places_of(&edit.text, &label).collect();
                for at in places.into_iter().rev() {
                    edit.text.replace_range(at..at + label.len(), &name);
                }
            }
        }
    }

    /// What tells the global at `start` from others of its name: None where
    /// it has the name alone, or is this function's own.
    fn global_note(&self, start: u64) -> Option<String> {
        let index = names(self.set);
        let name = self.name_at(start, &index)?;
        let label = self.global_label(start)?;
        let shared = index.shared.get(&name).map(Vec::len);
        let named = index.globals.get(&start);
        let owner = named.and_then(|named| named.owner.as_ref());
        let ends = self.ends.borrow().get(&start).cloned();
        let ends = ends.map_or_else(String::new, |front| format!("; also the end of {front}"));
        if label == name && (shared.is_none() || owner.is_some_and(|(_, of)| *of == self.entry)) {
            return (!ends.is_empty()).then(|| comment(&format!("0x{start:x}{ends}")));
        }
        let at = match label == name {
            true => format!("0x{start:x}"),
            false => format!("{name} at 0x{start:x}"),
        };
        Some(comment(&match (owner, shared) {
            (Some((owner, _)), _) => format!("{at}, static in {owner}{ends}"),
            (None, Some(count)) => format!("{at}, one of {count} of this name{ends}"),
            (None, None) => at + &ends,
        }))
    }

    /// The names of the text under `edits`, the whole of a function, with
    /// the `extern` lines and what the text says of names that are not one
    /// object's.
    pub(super) fn naming(&mut self, lines: &[SourceLine], edits: &[Vec<LineEdit>]) -> Naming {
        let mut said = BTreeSet::new();
        let externs = self.extern_lines(lines, edits, &mut said);
        let index = names(self.set);
        let labels = self.labels.borrow().given.clone();
        let mut notes: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        // Functions: two of one name, and one of several as a value.
        let mut called: HashMap<String, Vec<u64>> = HashMap::new();
        for address in labels.keys() {
            if self.name_at(*address, &index).is_none()
                && let Some(name) = self.function_name(*address)
                && index.shared.contains_key(&name)
            {
                called.entry(name).or_default().push(*address);
            }
        }
        for (name, places) in &called {
            for address in places {
                let value = self.function_values.borrow().contains(address);
                if *address == self.entry || places.len() == 1 && !value {
                    continue;
                }
                let line = lines.iter().position(|line| {
                    !line.text.starts_with("//")
                        && line.tokens.iter().any(|token| {
                            token.entity == Some(EntityRef::Address { address: *address })
                        })
                });
                if let (Some(line), Some(label)) = (line, labels.get(address)) {
                    let signature = self.callee_signature(*address);
                    let says = signature.map_or_else(
                        || name.clone(),
                        |signature| c::render_signature(name, &signature),
                    );
                    let note = format!("{label}: {says} at 0x{address:x}");
                    notes.entry(line).or_default().push(comment(&note));
                }
            }
        }
        // Globals no `extern` line declares.
        for (start, label) in &labels {
            if said.contains(start)
                || self.name_at(*start, &index).is_none()
                || self.function_name(*start).is_some()
            {
                continue;
            }
            let Some(note) = self.global_note(*start) else {
                continue;
            };
            let line = edits.iter().position(|edits| {
                (edits.iter()).any(|edit| places_of(&edit.text, label).next().is_some())
            });
            if let Some(line) = line.filter(|line| !externs.contains_key(&lines[*line].text)) {
                let note = format!("{label}: {note}");
                notes.entry(line).or_default().push(note);
            }
        }
        let notes = (notes.into_iter())
            .map(|(line, mut notes)| {
                notes.sort();
                (place_of_line(&lines[line]), notes.join("; "))
            })
            .collect();
        Naming {
            signs: HashMap::new(),
            undecided: HashSet::new(),
            labels,
            externs,
            notes,
            unsized_data: self.unsized_data.get(),
            parked: BTreeMap::new(),
        }
    }

    pub(super) fn name_at(&self, start: u64, index: &Names) -> Option<String> {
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
        let index = names(self.set);
        let name = self.name_at(start, &index)?;
        Some(self.labels.borrow_mut().give(start, &name, &index))
    }

    /// The names the text has given, by address.
    pub(super) fn labelled(&self) -> Vec<(u64, String)> {
        let labels = self.labels.borrow();
        let given = labels.given.iter();
        given.map(|(start, name)| (*start, name.clone())).collect()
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
            .name_at(address, &names(self.set))
            .is_some_and(|name| name.ends_with("`vftable'"))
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
            Stands::OrEnd(_) | Stands::AtEnd(_) if self.is_its_object(text, start, address) => {
                String::new()
            }
            Stands::OrEnd(name) => format!(" /* or the end of {name} */"),
            Stands::AtEnd(name) => {
                self.ends.borrow_mut().insert(address, name);
                String::new()
            }
            Stands::In => String::new(),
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
            None => {
                let name = self.untyped_global(address)?;
                if either.is_empty()
                    && !name.contains('`')
                    && !self.ends.borrow().contains_key(&address)
                {
                    self.unsized_data.set(true);
                }
                format!("&{name}")
            }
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
        let own = || self.array_before(address);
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

    /// `address`, a value of the program's, as one of the object it lies in,
    /// or the end of the object in front where that ends there: one past its
    /// end is an address of an array, of an array in a structure and of any
    /// object. For a number or a pointer in front only where the text has
    /// its address too: few programs step over one.
    ///
    /// None for the last element of an array, or a last member, right before
    /// an array: it may be meant as the element before the first of that.
    fn array_before(&self, address: u64) -> Option<Stands> {
        let element = |global: &GlobalEntry| match self.strip(&global.ty) {
            Ty::Array { of, .. } => {
                size_align(&of, &self.abi, &self.resolvers).map(|(size, _)| size)
            }
            _ => None,
        };
        if let Some((start, global)) = self.enclosing(address)
            && element(global).map_or(address > start, |size| {
                start + global.size - address <= size
            })
            && let Some((next, after)) = self.globals.range(start + global.size..).next()
            && element(after).is_some_and(|size| next - address <= size)
        {
            return None;
        }
        let scalar = |global: &GlobalEntry| {
            matches!(
                self.strip(&global.ty),
                Ty::Base { .. }
                    | Ty::Pointer { .. }
                    | Ty::Named {
                        kind: DefKind::Enum,
                        ..
                    }
            )
        };
        let ends = (self.globals.range(..address).next_back()).filter(|(start, global)| {
            global.size == global.whole
                && address - **start == global.size
                && (!scalar(global) || self.has_address(**start))
        });
        let Some((&front, _)) = ends else {
            return Some(Stands::In);
        };
        let used = self.used.contains(&front);
        let name = match used {
            true => self.global_label(front),
            false => self.name_at(front, &names(self.set)),
        };
        Some(match name {
            Some(name) if name.contains('`') => Stands::In,
            Some(name) if used => Stands::OrEnd(name),
            Some(name) => Stands::AtEnd(name),
            None => Stands::In,
        })
    }

    /// Whether the address at `start` of `text` is the object that starts
    /// there and not the end of the one in front: the `this` of a member
    /// function of its class or of a base of it, and the object in front
    /// does not end with one of that class.
    fn is_its_object(&self, text: &str, start: usize, address: u64) -> bool {
        let of_class = || {
            let code = operand::code(text)?;
            let mut from = start;
            while let Some((open, _)) = operand::conversion(&code, from) {
                from = open;
            }
            let called = code[..from].strip_suffix('(')?;
            let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let callee = called[called.trim_end_matches(word).len()..].strip_prefix("sub_")?;
            let signature = self.callee_signature(u64::from_str_radix(callee, 16).ok()?)?;
            let (name, ty) = signature.params.first()?;
            let Ty::Pointer { to, .. } = self.strip(ty) else {
                return None;
            };
            let class = self.strip(&to);
            if name != "this" || !matches!(class, Ty::Named { .. }) {
                return None;
            }
            let object = self.globals.get(&address)?;
            let (_, front) = self.globals.range(..address).next_back()?;
            Some(self.starts_with(&object.ty, &class, 0) && !self.ends_with(&front.ty, &class, 0))
        };
        of_class().unwrap_or(false)
    }

    /// Whether `ty` is `class`, or has it as its first base.
    fn starts_with(&self, ty: &Ty, class: &Ty, depth: usize) -> bool {
        let ty = self.strip(ty);
        ty == *class
            || depth < 16
                && self.aggregate(&ty).is_some_and(|def| {
                    (def.fields.iter()).any(|field| {
                        field.offset == 0
                            && bases::is_base(&field.name)
                            && self.starts_with(&field.ty, class, depth + 1)
                    })
                })
    }

    /// Whether the last bytes of `ty` may be a `class`.
    fn ends_with(&self, ty: &Ty, class: &Ty, depth: usize) -> bool {
        let ty = self.strip(ty);
        if depth > 16 || self.starts_with(&ty, class, 0) {
            return true;
        }
        if let Ty::Array { of, .. } = &ty {
            return self.ends_with(of, class, depth + 1);
        }
        let Some(def) = self.aggregate(&ty) else {
            // Not known what is in it.
            let kinds = [DefKind::Struct, DefKind::Union];
            return matches!(ty, Ty::Named { kind, .. } if kinds.contains(&kind));
        };
        def.fields.iter().any(|field| {
            let size = size_align(&field.ty, &self.abi, &self.resolvers);
            size.is_none_or(|(size, _)| Some(field.offset + size) == def.size)
                && self.ends_with(&field.ty, class, depth + 1)
        })
    }

    /// Whether the text has `&g_X` of the object at `start`.
    fn has_address(&self, start: u64) -> bool {
        let named = format!("&g_{start:x}");
        self.codes.iter().any(|code| {
            (code.match_indices(&named))
                .any(|(at, _)| !code[at + named.len()..].starts_with(|c: char| c.is_alphanumeric()))
        })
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
            return self.array_before(address);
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
            return self.array_before(address);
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
        let name = self.function_label(address)?;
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
                && let Some(name) = self.function_label(address)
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
    /// as they were. By the line's text; empty for a line with nothing left
    /// to declare. `said` gets the globals declared.
    fn extern_lines(
        &mut self,
        lines: &[SourceLine],
        edits: &[Vec<LineEdit>],
        said: &mut BTreeSet<u64>,
    ) -> HashMap<String, String> {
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
        for line in lines {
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
                                said.insert(start);
                                let note = self.global_note(start);
                                objects.push(format!(
                                    "extern {}{};",
                                    c::render(&ty, &label),
                                    noted(note)
                                ));
                            }
                            if raw {
                                kept.push(format!("{stars}{name}{array}"));
                            }
                        }
                        (Some(address), None) if !raw && self.untyped_global(address).is_some() => {
                            changed = true;
                            let label = self.untyped_global(address).unwrap_or_default();
                            said.insert(address);
                            let note = noted(self.global_note(address));
                            kept.push(format!("{stars}{label}{array}{note}"));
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
                out.insert(line.text.clone(), text);
            }
        }
        out
    }
}
