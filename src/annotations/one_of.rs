//! Marks at the names that are one of several of a function.
//!
//! One address may have the names of several functions: a linker leaves one
//! copy of functions with equal code (`/OPT:ICF`, `--icf=all`), and GCC makes
//! such functions aliases of one (`-fipa-icf`). The text has one of the names
//! at a call of it and where its address is taken, and the source may have had
//! another: `Beta::total(p) /* or Alpha::sum */`, `none() /* one of 3 */`.
//!
//! Names that differ in their template arguments alone, and overloads, are one
//! name here. A name chosen by the class of the object a call passes
//! (`crate::types::present::one_of`) has the mark too.
//!
//! The marks are written last, into the text every other layer wrote, and only
//! at a call or where the name is a function's as a value. A variable, a member
//! and a structure may have the name too, and are none of several.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};

use super::AnnotationSet;
use crate::decompile::SourceLine;
use crate::decompile::guesses::{MARKER, code_ranges};
use crate::decompile::tokens::{EntityRef, TokenKind};
use crate::function_index::{FunctionIndex, NameKind};
use crate::onecall::Session;
use crate::types::present::one_of::{Shown, calls_variable};
use crate::types::present::{argument_list, places_of};
use crate::types::store;

/// The most names kept of one address.
pub(crate) const MAX_NAMES: usize = 16;

/// The most names the line before a function lists.
const MAX_LISTED: usize = 4;

/// The longest name a mark spells.
const MAX_SPELLED: usize = 64;

/// Names, without leading underscores, that Microsoft's runtime library and
/// compiler give one function of theirs, and the one kept for both.
const SYNONYMS: [(&str, &str); 4] = [
    ("memcpy", "memmove"),
    ("strcmpi", "stricmp"),
    ("alloca_probe", "chkstk"),
    ("global_delete", "empty_global_delete"),
];

/// What a function's name says without its template arguments and without what
/// a compiler adds to it: names equal here are one to a reader.
pub(crate) fn plain(name: &str) -> String {
    // As PDB records and as decorated names spell them.
    const DELETING: [&str; 4] = [
        "`vector deleting destructor'",
        "`scalar deleting destructor'",
        "vector_deleting_destructor",
        "scalar_deleting_destructor",
    ];
    if let Some(class) = DELETING.iter().find_map(|end| name.strip_suffix(end)) {
        return plain(class) + "`deleting destructor'";
    }
    let mut out = String::with_capacity(name.len());
    let mut depth = 0usize;
    for (at, c) in name.char_indices() {
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '>');
        match c {
            // `operator<`, `<lambda_1>`: no arguments.
            '<' if depth > 0
                || !out.ends_with("operator")
                    && !out.ends_with("operator<")
                    && name[..at].ends_with(word) =>
            {
                depth += 1;
            }
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    if !out.contains("::") {
        // `foo.localalias`, `foo.isra.0`, and `__foo` beside `foo`.
        let end = out.find('.').filter(|end| *end > 0).unwrap_or(out.len());
        let bare = out[..end].trim_start_matches('_');
        if !bare.is_empty() {
            let known = SYNONYMS.iter().find(|(other, _)| *other == bare);
            return known.map_or(bare, |(_, name)| name).to_owned();
        }
    }
    out
}

/// The different names of `names`, in order, and how many there are.
pub(crate) fn different<'n>(names: impl IntoIterator<Item = &'n str>) -> Option<Value> {
    let mut found: Vec<String> = names.into_iter().map(plain).collect();
    found.sort_unstable();
    found.dedup();
    // A deleting destructor whose symbol gives the class without its scope.
    let all = found.clone();
    found.retain(|name| {
        let scoped = format!("::{name}");
        !(name.ends_with("`deleting destructor'") && all.iter().any(|all| all.ends_with(&scoped)))
    });
    (found.len() > 1).then(|| {
        let count = found.len();
        found.truncate(MAX_NAMES);
        json!({"count": count, "names": found})
    })
}

/// The names of one address.
#[derive(Debug, Clone)]
struct Several {
    count: usize,
    names: Vec<String>,
}

impl Several {
    fn read(value: &Value) -> Option<Self> {
        let names = value["names"].as_array()?.iter();
        Some(Self {
            count: usize::try_from(value["count"].as_u64()?).ok()?,
            names: names
                .filter_map(|name| Some(name.as_str()?.to_owned()))
                .collect(),
        })
    }

    fn with(self, other: &Self) -> Self {
        let mut names: Vec<String> = [self.names, other.names.clone()].concat();
        names.sort_unstable();
        names.dedup();
        Self {
            count: names.len().max(self.count).max(other.count),
            names,
        }
    }

    /// The comment behind a call that has the name `shown`.
    fn mark(&self, shown: &str) -> String {
        let shown = plain(shown);
        // An instance of a template may be printed as one identifier.
        let exact = self.names.iter().any(|name| spelled(name) == shown);
        let same = |name: &String| {
            (shown.strip_prefix(&spelled(name)))
                .is_some_and(|rest| rest.is_empty() || !exact && rest.starts_with('_'))
        };
        let mut others = self.names.iter().filter(|name| !same(name));
        if self.count == 2
            && let (Some(other), None) = (others.next(), others.next())
            && other.len() <= MAX_SPELLED
        {
            return format!(" /* or {} */", spelled(other));
        }
        format!(" /* one of {} */", self.count)
    }

    /// The line before a function that has these names.
    fn line(&self) -> String {
        let listed = self.names.len().min(MAX_LISTED);
        let mut line = format!(
            "// name: one of {}",
            self.names[..listed]
                .iter()
                .map(|name| spelled(name))
                .collect::<Vec<_>>()
                .join(", ")
        );
        if self.count > listed {
            line.push_str(&format!(" and {} more", self.count - listed));
        }
        line.push_str(" (functions of equal code at this address)");
        line
    }
}

/// A name as a comment has it.
fn spelled(name: &str) -> String {
    crate::ident::display(name).replace("*/", "* /")
}

/// The names of the functions of an index that have several.
type Aliases = Arc<HashMap<u64, Several>>;

fn aliases(index: &FunctionIndex) -> Aliases {
    // Of the index asked last: a sweep asks one for each function.
    static KEPT: Mutex<Option<(String, Aliases)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((id, known)) = &*kept
        && id == index.index_id()
    {
        return known.clone();
    }
    let mut at: HashMap<usize, Vec<String>> = HashMap::new();
    for ordinal in 0..index.name_count() {
        let name = index.name(ordinal);
        if name.kind == NameKind::Function
            && name.inferred_from.is_none()
            && let Some(function) = name.function
        {
            at.entry(function).or_default().push(name.name.to_owned());
        }
    }
    let found = at
        .into_iter()
        .filter(|(_, names)| names.len() > 1)
        .filter_map(|(function, names)| {
            let names: Vec<String> = names.iter().map(|name| source_name(name)).collect();
            let several = different(names.iter().map(String::as_str))?;
            Some((index.function(function).address, Several::read(&several)?))
        })
        .collect();
    let found = Arc::new(found);
    *kept = Some((index.index_id().to_owned(), Arc::clone(&found)));
    found
}

/// The qualified name of a symbol, or it as it is.
pub(crate) fn source_name(symbol: &str) -> String {
    crate::demangle_msvc::qualified_name(symbol)
        .or_else(|| crate::classes::demangle::itanium_symbol(symbol).map(|symbol| symbol.qualified))
        .or_else(|| crate::symbols::demangle(symbol).map(|(text, _)| text))
        .or_else(|| {
            // Of a class template's instance: `??_G?$Box@H@@UEAAPEAXI@Z`.
            let class = (symbol.strip_prefix("??_G?$")).or(symbol.strip_prefix("??_E?$"))?;
            let (class, _) = class.split_once('@')?;
            Some(format!("{class}::`deleting destructor'"))
        })
        .unwrap_or_else(|| symbol.to_owned())
}

/// The stored lines a decompile answer shows.
#[derive(Debug)]
pub(crate) struct Page {
    entry: u64,
    artifact: String,
    offset: usize,
    returned: usize,
}

impl Page {
    pub(super) fn of(answer: &Value) -> Option<Self> {
        answer["pseudocode"].as_str()?;
        let number = |value: &Value| usize::try_from(value.as_u64()?).ok();
        Some(Self {
            entry: super::present::parse_hex(answer.get("address")?)?,
            artifact: answer["decompilation"]["artifact_id"].as_str()?.to_owned(),
            offset: number(&answer["offset"]).unwrap_or(0),
            returned: number(&answer["lines_returned"])?,
        })
    }

    pub(super) fn apply(&self, session: &Session<'_>, text: &str) -> Option<String> {
        let lines = crate::onecall::answer_lines(
            session.root,
            session.binary_id,
            Some(session),
            self.entry,
            &self.artifact,
            self.offset,
            self.returned,
        )
        .ok()?;
        let mut texts: Vec<String> = text.split_terminator('\n').map(str::to_owned).collect();
        mark(session, self.entry, &lines, &mut texts, self.offset == 0);
        let end = if text.ends_with('\n') { "\n" } else { "" };
        Some(texts.join("\n") + end)
    }
}

/// Writes the marks into `texts`, what the layers show of the stored `lines`
/// of the function at `entry`, and with `first`, where it has several names
/// itself, a line that lists them.
pub(crate) fn mark(
    session: &Session<'_>,
    entry: u64,
    lines: &[SourceLine],
    texts: &mut Vec<String>,
    first: bool,
) {
    let set = (session.annotations_shown.get())
        .then(|| super::load(session.root, session.binary_id).ok())
        .flatten();
    let set = set.as_deref();
    let index = session.stored_function_index().ok().flatten();
    let aliases = index.as_deref().map(aliases);
    let pe = (index.as_deref()).is_some_and(|index| index.header.format.starts_with("pe"));
    let several = |address: u64| several(set, aliases.as_deref(), pe, address);
    let shown = session.one_of.borrow();
    let shown = (shown.as_ref())
        .filter(|(of, _)| *of == entry && session.types_shown.get())
        .map(|(_, shown)| Cow::Borrowed(shown))
        .unwrap_or_else(|| Cow::Owned(stored_names(lines)));
    let mark_of = |name: &str, address: u64| {
        (address != entry && !name.starts_with("sub_"))
            .then(|| several(address))
            .flatten()
            .map(|several| several.mark(name))
    };
    let mut calls: BTreeMap<&str, Vec<Called>> = BTreeMap::new();
    for (name, address) in &shown.calls {
        calls.entry(name).or_default().push(match address {
            Some(address) => Called::Function(mark_of(name, *address)),
            None => Called::Variable,
        });
    }
    calls.retain(|_, calls| (calls.iter()).any(|call| matches!(call, Called::Function(Some(_)))));
    let mut values: BTreeMap<&str, String> = BTreeMap::new();
    for (name, address) in &shown.values {
        // The text does not tell the function from the variable.
        if !shown.variables.contains(name)
            && let Some(mark) = mark_of(name, *address)
        {
            values.insert(name, mark);
        }
    }
    write_marks(texts, calls, &values, &shown.variables);
    if first && let Some(several) = several(entry) {
        // The `// partial:` line stays the first.
        let at = usize::from(
            texts
                .first()
                .is_some_and(|line| line.starts_with("// partial:")),
        );
        texts.insert(at, several.line());
    }
}

/// The names of the function at `address`, where they differ to a reader and
/// no user names it.
fn several(
    set: Option<&AnnotationSet>,
    aliases: Option<&HashMap<u64, Several>>,
    pe: bool,
    address: u64,
) -> Option<Several> {
    let mut stated = None;
    if let Some(set) = set {
        if set.function_name(address).is_some() {
            return None;
        }
        let key = super::address_key(address);
        stated = [store::SIGNATURE, store::PUBLIC]
            .into_iter()
            .find_map(|kind| set.get(kind, &key));
        // Without unpacking every function's entry.
        let packed = |entry: &super::Entry| {
            (entry.value["packed"].as_str()).is_none_or(|text| text.contains("one_of_names"))
        };
        if let Some(entry) = stated.filter(|entry| packed(entry))
            && let Some(several) = Several::read(&store::unpack(&entry.value)["one_of_names"])
        {
            // The symbols of an ELF image name functions its debug
            // information does not describe.
            let more = aliases.and_then(|aliases| aliases.get(&address));
            return Some(match more.filter(|_| !pe) {
                Some(more) => several.with(more),
                None => several,
            });
        }
    }
    // An export is a further name of a function a PDB names.
    if pe && stated.is_some() {
        return None;
    }
    aliases?.get(&address).cloned()
}

/// The names the stored lines have, which no types changed.
fn stored_names(lines: &[SourceLine]) -> Shown {
    let mut shown = Shown::default();
    for line in lines {
        for token in &line.tokens {
            let start = token.start as usize;
            let end = start + usize::from(token.len);
            let Some(name) = line.text.get(start..end).map(str::to_owned) else {
                continue;
            };
            let address = match token.entity {
                Some(EntityRef::Address { address }) => Some(address),
                _ => None,
            };
            let call = line.text[end..].starts_with('(');
            match token.kind {
                TokenKind::Param | TokenKind::Local => {
                    if calls_variable(line, token) {
                        shown.calls.push((name.clone(), None));
                    }
                    shown.variables.insert(name);
                }
                TokenKind::Function | TokenKind::Import | TokenKind::Global if call => {
                    if let Some(address) = address {
                        shown.calls.push((name, Some(address)));
                    }
                }
                // A function's address as a value may be a global's token.
                TokenKind::Function | TokenKind::Global => {
                    if let Some(address) = address {
                        shown.values.insert(name, address);
                    }
                }
                _ => {}
            }
        }
    }
    shown
}

/// What a name before arguments is.
#[derive(Debug, Clone, PartialEq)]
enum Called {
    /// A function, with the mark behind its call.
    Function(Option<String>),
    /// A variable that holds an address.
    Variable,
}

/// Behind a call that may be one of a function of several names: something else
/// the text calls has the name too, and the text has not the calls it had.
const UNSURE: &str = " /* may be one of several */";

/// Puts the marks into `texts`: of `calls`, what each call of the name was in
/// the order of the text, behind the call, and of `values` behind the name.
fn write_marks(
    texts: &mut [String],
    calls: BTreeMap<&str, Vec<Called>>,
    values: &BTreeMap<&str, String>,
    variables: &BTreeSet<String>,
) {
    if calls.is_empty() && values.is_empty() {
        return;
    }
    let mut places: Vec<(usize, usize, String)> = Vec::new();
    for (name, mut calls) in calls {
        let found: Vec<(usize, usize)> = (texts.iter().enumerate())
            .flat_map(|(line, text)| call_ends(text, name).into_iter().map(move |at| (line, at)))
            .collect();
        // A variable's may still be `(*fill)(id)`.
        if found.len() != calls.len() {
            calls.retain(|call| *call != Called::Variable);
        }
        if found.len() != calls.len() {
            let known = !variables.contains(name) && calls.iter().all(|call| *call == calls[0]);
            let call = match known {
                true => calls.swap_remove(0),
                false => Called::Function(Some(UNSURE.to_owned())),
            };
            calls = vec![call; found.len()];
        }
        for ((line, at), call) in found.into_iter().zip(calls) {
            if let Called::Function(Some(mark)) = call {
                places.push((line, at, mark));
            }
        }
    }
    for (name, mark) in values {
        for (line, text) in texts.iter().enumerate() {
            places.extend((value_ends(text, name).into_iter()).map(|at| (line, at, mark.clone())));
        }
    }
    places.sort_unstable();
    for (line, at, mark) in places.into_iter().rev() {
        texts[line].insert_str(at, &mark);
    }
}

/// Where `text`, a line of a function's body, has `name` in its code: where the
/// name begins, and where it ends with the mark of a guess.
fn code_places(text: &str, name: &str) -> Vec<(usize, usize)> {
    // The declarations before the function and its header have no call.
    if !text.starts_with(' ') || text.trim_start().starts_with("extern ") {
        return Vec::new();
    }
    let mut places = places_of(text, name).peekable();
    if places.peek().is_none() {
        return Vec::new();
    }
    let ranges = code_ranges(text);
    places
        .filter(|at| ranges.iter().any(|range| range.contains(at)))
        // `struct item *p`, `item v1`, `new item(1)`.
        .filter(|at| {
            let before = text[..*at].trim_end();
            let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let last = &before[before.trim_end_matches(word).len()..];
            last.is_empty() || matches!(last, "return" | "else" | "do" | "case" | "throw")
        })
        .map(|at| {
            let end = at + name.len();
            let marked = text[end..].starts_with(MARKER);
            (at, if marked { end + MARKER.len() } else { end })
        })
        .collect()
}

/// Behind each call of `name` in `text`.
fn call_ends(text: &str, name: &str) -> Vec<usize> {
    (code_places(text, name).into_iter())
        .filter(|(_, end)| text[*end..].starts_with('('))
        .map(|(_, end)| argument_list(text, end).map_or(end, |(_, close)| close + 1))
        .collect()
}

/// Behind each place of `text` where `name` may be a function's as a value: no
/// type, `(item *)p`, and nothing that is assigned to or has members.
fn value_ends(text: &str, name: &str) -> Vec<usize> {
    (code_places(text, name).into_iter())
        .filter(|(start, end)| {
            let before = text[..*start].trim_end();
            let after = text[*end..].trim_start();
            let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let assigned = after.starts_with('=') && !after.starts_with("==");
            !(assigned
                || before.ends_with("sizeof(")
                || after.starts_with(['(', '<', '*', '[', '.'])
                || ["->", "++", "--"]
                    .iter()
                    .any(|sign| after.starts_with(sign))
                || after.starts_with(word))
        })
        .map(|(_, end)| end)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_differ_in_template_arguments_or_decoration_are_one() {
        for (one, other) in [
            ("Box<int>::bytes", "Box<Pair<int,char> >::bytes"),
            ("Box::get<int>", "Box::get<float>"),
            (
                "A::`vector deleting destructor'",
                "A::`scalar deleting destructor'",
            ),
            (
                "A::scalar_deleting_destructor",
                "A::`vector deleting destructor'",
            ),
            ("write", "__write"),
            ("_stricmp", "_strcmpi"),
            ("work.localalias", "work"),
        ] {
            assert_eq!(plain(one), plain(other), "{one} {other}");
        }
        for (one, other) in [
            ("Alpha::sum", "Beta::sum"),
            ("Alpha::sum", "Alpha::total"),
            ("Alpha::operator<", "Alpha::operator<<"),
            ("Alpha::operator<", "Alpha::operator>"),
            ("Alpha::operator->", "Alpha::operator-"),
            ("<lambda_1>::operator()", "<lambda_2>::operator()"),
            ("Box<int>::from", "Box<int>::to"),
        ] {
            assert_ne!(plain(one), plain(other), "{one} {other}");
        }
    }

    #[test]
    fn the_two_deleting_destructors_of_a_template_instance_are_one() {
        let names = |record: &'static str, class: &str| {
            let symbols = ["??_G", "??_E"].map(|kind| format!("{kind}?${class}@H@@UEAAPEAXI@Z"));
            let names = symbols.map(|symbol| source_name(&symbol));
            different([record].into_iter().chain(names.iter().map(String::as_str)))
        };
        let record = "ns::Box<int>::`scalar deleting destructor'";
        assert!(names(record, "Box").is_none());
        assert_eq!(names(record, "Bag").unwrap()["count"], 2);
        assert_eq!(names("release", "Box").unwrap()["count"], 2);
    }

    /// The marks of `calls` and of `values` in `text`.
    fn marked(text: &str, calls: &[(&str, Option<&str>)], values: &[(&str, &str)]) -> String {
        let mut by_name: BTreeMap<&str, Vec<Called>> = BTreeMap::new();
        for (name, mark) in calls {
            let mark = mark.map(|mark| format!(" /* {mark} */"));
            by_name
                .entry(name)
                .or_default()
                .push(Called::Function(mark));
        }
        let values = (values
            .iter()
            .map(|(name, mark)| (*name, format!(" /* {mark} */"))))
        .collect();
        let mut texts: Vec<String> = text.lines().map(str::to_owned).collect();
        write_marks(&mut texts, by_name, &values, &BTreeSet::new());
        texts.join("\n")
    }

    #[test]
    fn a_mark_stands_behind_the_call_or_the_name() {
        let calls = [
            ("Beta::total", Some("or Alpha::sum")),
            ("takes", Some("one of 3")),
        ];
        let values = [("takes", "one of 3")];
        for (text, expected) in [
            (
                "    return takes(Beta::total(p), 3) + 1;",
                "    return takes(Beta::total(p) /* or Alpha::sum */, 3) /* one of 3 */ + 1;",
            ),
            (
                "    f(\"takes(\", ')', takes);",
                "    f(\"takes(\", ')', takes /* one of 3 */);",
            ),
            (
                "    takes/*~*/(\")\", 1); // takes(2)",
                "    takes/*~*/(\")\", 1) /* one of 3 */; // takes(2)",
            ),
            (
                "    p->takes(1); NotBeta::total(1);",
                "    p->takes(1); NotBeta::total(1);",
            ),
            ("int takes(int a) {", "int takes(int a) {"),
        ] {
            assert_eq!(marked(text, &calls, &values), expected);
        }
    }

    #[test]
    fn a_type_a_member_and_a_variable_of_the_name_have_no_mark() {
        let calls = [("item", Some("one of 3"))];
        for text in [
            "    struct item *v1 = b->item + c.item;",
            "    item *v1 = (item *)p;",
            "    item v1 = *(struct item *)p;",
            "    v1 = sizeof(item) + sizeof(struct item);",
            "    int item = item * 3 + item[2];",
        ] {
            assert_eq!(marked(text, &calls, &[("item", "one of 3")]), text);
        }
        assert_eq!(
            marked("    return item(b) * item + 3;", &calls, &[]),
            "    return item(b) /* one of 3 */ * item + 3;"
        );
    }

    /// Two overloads, or a function and a variable that holds one.
    #[test]
    fn each_call_of_a_name_has_its_own_mark() {
        let calls = [("put", Some("or a")), ("put", None), ("put", Some("or b"))];
        assert_eq!(
            marked("    put(put(1));\n    put(2);", &calls, &[]),
            "    put(put(1)) /* or a */;\n    put(2) /* or b */;"
        );
        assert_eq!(
            marked("    put(1);", &calls, &[]),
            "    put(1) /* may be one of several */;"
        );
    }

    #[test]
    fn a_call_of_a_variable_of_the_name_has_no_mark() {
        let quota = || Called::Function(Some(" /* or quota */".to_owned()));
        let marked = |text: &str, calls: &[Called]| {
            let mut texts = [text.to_owned()];
            let calls = BTreeMap::from([("usage", calls.to_vec())]);
            let variables = BTreeSet::from(["usage".to_owned()]);
            write_marks(&mut texts, calls, &BTreeMap::new(), &variables);
            texts.concat()
        };
        assert_eq!(
            marked(
                "    return usage(1) * usage(2);",
                &[Called::Variable, quota()]
            ),
            "    return usage(1) * usage(2) /* or quota */;"
        );
        assert_eq!(
            marked(
                "    return (*usage)(1) * usage(2);",
                &[Called::Variable, quota()]
            ),
            "    return (*usage)(1) * usage(2) /* or quota */;"
        );
        assert_eq!(
            marked("    return usage(1);", &[quota(), quota()]),
            "    return usage(1) /* may be one of several */;"
        );
    }

    #[test]
    fn two_names_are_spelled_and_more_are_counted() {
        let of = |names: &[&str]| {
            Several::read(&different(names.iter().copied()).expect("they differ")).unwrap()
        };
        let two = of(&["Beta::total", "Alpha::sum"]);
        assert_eq!(two.mark("Beta::total"), " /* or Alpha::sum */");
        assert_eq!(two.mark("Alpha::sum"), " /* or Beta::total */");
        let made = of(&["describe<Alpha>", "other"]);
        assert_eq!(made.mark("describe_Alpha"), " /* or other */");
        let longer = of(&["merged", "merged_too"]);
        assert_eq!(longer.mark("merged_too"), " /* or merged */");
        assert_eq!(longer.mark("merged"), " /* or merged_too */");
        let three = of(&["c", "a", "b"]);
        assert_eq!(three.mark("a"), " /* one of 3 */");
        assert!(three.line().starts_with("// name: one of a, b, c ("));
        assert!(different(["Box<int>::bytes", "Box<float>::bytes"]).is_none());
    }
}
