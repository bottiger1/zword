//! Protected regions of a function's exception tables, marked in its text.
//!
//! Each region is a set of address ranges whose calls send their
//! exceptions to one handler: an x86-64 ELF landing pad whose action chain
//! catches a type (rows grouped by landing pad), the catch funclets of a
//! PE FH4 try block, an FH3 catch, a C `__except` or `__finally` scope.
//! Cleanup-only rows (destructors) are not regions: no `try` in the source
//! produces them.
//!
//! The text is marked by its calls: every line cites the call instructions
//! it prints. A run of lines whose calls all lie in the region, with no
//! call outside it and no label between them, is extended to whole
//! statements (balanced braces, inside one routine) and enclosed in a
//! `// try region N begins: ...` and a `// try region N ends` line; where the
//! extension put lines before the first call, which may run before the region
//! begins, the first one says `// try region N covers the calls up to its end:
//! ...`. A run
//! that cannot be extended without taking in a call outside the region or
//! a label, or that would cross another region's run, has each of its
//! lines marked on its own (`// try region N covers the calls of the next
//! line: ...`). A line that prints calls both inside and outside the region
//! is not marked. Lines without calls are not evidence either way; between
//! two marked calls they are inside the markers.
//!
//! The markers are comment lines: no statement changes.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::analysis::{ExceptionCleanup, FunctionGraph};

use super::SourceLine;
use super::tokens::TokenKind;

/// Types named in one region's description, at most.
const MAX_NAMED: usize = 8;

/// What [`Region::keyword`] may be.
pub(crate) const KEYWORDS: [&str; 3] = ["try", "__try", "catch-all"];

/// One protected region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Region {
    pub number: usize,
    /// `try`, `__try` or `catch-all`, one of [`KEYWORDS`].
    pub keyword: &'static str,
    pub ranges: Vec<Range<u64>>,
    /// Where exceptions from its calls go, for the marker lines.
    pub handler: String,
    /// The ELF landing pad the region's exceptions go to.
    pub landing_pad: Option<u64>,
    /// How the region prints as a `try` statement with its catch clauses,
    /// when its calls form one block of whole statements; `None` when the
    /// tables leave a clause unknown.
    pub structure: Option<Structure>,
}

/// The catch clauses of a region that may print as a `try` statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Structure {
    /// Each clause in the order the handler tries them: what `catch (...)`
    /// says, and the selector the routine is entered with.
    pub catches: Vec<(String, i64)>,
    /// The selector the routine is entered with when no clause matches and
    /// it runs cleanups first (a cleanup at the end of the action chain).
    pub cleanup: Option<i64>,
    /// The routine every clause goes on in.
    pub routine: String,
    /// Every clause catches any type: such a region is printed as a `try`
    /// only when its handler can go on (`handler_goes_on`).
    pub any_only: bool,
}

/// The caught type as C++ spells it, from its mangled name.
pub(crate) fn type_text(clause: &crate::analysis::ExceptionClause) -> String {
    if clause.catch_all {
        return "any type".to_owned();
    }
    match (&clause.type_name, clause.type_info) {
        (Some(name), _) => {
            // GCC marks a type local to a translation unit with '*'.
            let body = name.strip_prefix('*').unwrap_or(name);
            crate::classes::demangle::itanium_type(body).unwrap_or_else(|| name.clone())
        }
        (None, Some(type_info)) => format!("the type of type_info 0x{type_info:x}"),
        (None, None) => "a type not read".to_owned(),
    }
}

/// The qualified name of a class a TypeDescriptor names (`Animal@zoo@@`,
/// after `.?AV`): simple names, innermost first, ended by `@@`. `None` for
/// templates, back-references or anything else.
fn msvc_class_name(rest: &str) -> Option<String> {
    let body = rest.strip_suffix("@@")?;
    let parts: Vec<&str> = body.split('@').collect();
    let simple = |part: &&str| {
        part.as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    };
    parts
        .iter()
        .all(simple)
        .then(|| parts.iter().rev().copied().collect::<Vec<_>>().join("::"))
}

/// The type an FH4 catch clause names, as C++ spells it when its
/// decorated name is a class, structure or union.
pub(crate) fn pe_type_text(clause: Option<&crate::analysis::PeCatchClause>) -> String {
    let Some(clause) = clause else {
        return "a type not read".to_owned();
    };
    if clause.catch_all {
        return "any type".to_owned();
    }
    let class = clause.type_name.as_deref().and_then(|name| {
        let rest = name
            .strip_prefix(".?AV")
            .or_else(|| name.strip_prefix(".?AU"))
            .or_else(|| name.strip_prefix(".?AT"))?;
        msvc_class_name(rest)
    });
    match (class, &clause.type_name, clause.type_descriptor) {
        (Some(class), _, _) => {
            let mut text = String::new();
            for (bit, word) in [(1, "const "), (2, "volatile "), (4, "__unaligned ")] {
                if clause.qualifiers & bit != 0 {
                    text.push_str(word);
                }
            }
            text.push_str(&class);
            if clause.qualifiers & 8 != 0 {
                text.push('&');
            }
            let rest = clause.qualifiers & !0xf;
            if rest != 0 {
                text.push_str(&format!(" (adjectives 0x{rest:x})"));
            }
            text
        }
        (None, Some(name), _) if clause.qualifiers != 0 => {
            format!(
                "the type decorated {name} (adjectives 0x{:x})",
                clause.qualifiers
            )
        }
        (None, Some(name), _) => format!("the type decorated {name}"),
        (None, None, Some(descriptor)) => format!("the type of TypeDescriptor 0x{descriptor:x}"),
        (None, None, None) => "a type not read".to_owned(),
    }
}

fn listed(items: &[String]) -> String {
    let mut text = items
        .iter()
        .take(MAX_NAMED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if items.len() > MAX_NAMED {
        text.push_str(&format!(" and {} more", items.len() - MAX_NAMED));
    }
    text
}

/// The regions of an x86-64 ELF function: rows grouped by landing pad,
/// taking each row whose action chain has a catch. Numbered by their
/// lowest address.
pub(crate) fn elf(cleanup: &ExceptionCleanup) -> Vec<Region> {
    struct Group<'c> {
        ranges: Vec<Range<u64>>,
        types: Vec<String>,
        /// The action chain of every row, when all rows have the same.
        chain: Option<&'c [crate::analysis::ExceptionClause]>,
    }
    let mut by_pad: BTreeMap<u64, Group> = BTreeMap::new();
    for row in &cleanup.evidence.call_sites {
        let Some(pad) = row.landing_pad else {
            continue;
        };
        if !row.clauses.iter().any(|clause| clause.filter > 0) {
            continue;
        }
        let group = by_pad.entry(pad).or_insert_with(|| Group {
            ranges: Vec::new(),
            types: Vec::new(),
            chain: Some(&row.clauses),
        });
        group.ranges.push(row.protected_start..row.protected_end);
        if group.chain != Some(&row.clauses[..]) {
            group.chain = None;
        }
        for clause in row.clauses.iter().filter(|clause| clause.filter > 0) {
            let text = type_text(clause);
            if !group.types.contains(&text) {
                group.types.push(text);
            }
        }
    }
    numbered(
        by_pad
            .into_iter()
            .map(|(pad, group)| {
                let Group {
                    ranges,
                    types,
                    chain,
                } = group;
                // A landing pad that only catches every type is what a
                // `catch (...)` compiles to, and also what Clang adds where
                // an exception must end in std::terminate (a call during
                // unwinding, a noexcept function): not named a try.
                let any_only = types.iter().all(|text| text == "any type");
                Region {
                    number: 0,
                    keyword: if any_only { "catch-all" } else { "try" },
                    ranges,
                    handler: if any_only {
                        format!(
                            "exceptions from its calls go to landing_pad_{pad:x}, which catches any type (a try with catch (...), or a call whose exceptions the compiler sends to std::terminate)"
                        )
                    } else {
                        format!(
                            "exceptions from its calls go to landing_pad_{pad:x}, which catches {}",
                            listed(&types)
                        )
                    },
                    landing_pad: Some(pad),
                    structure: chain.and_then(|chain| elf_structure(chain, pad, any_only)),
                }
            })
            .collect(),
    )
}

/// The catch clauses of an action chain, when each is known: catches of
/// named types or of any type, in order, and whether it has a cleanup. An
/// exception specification or a type not read leaves the region a marked
/// one.
///
/// A cleanup may come anywhere in the chain (GCC puts that of an object
/// declared inside the try first): the pad is entered with the selector
/// of the first clause that catches the exception wherever the cleanup is,
/// and with 0 when none does.
fn elf_structure(
    chain: &[crate::analysis::ExceptionClause],
    pad: u64,
    any_only: bool,
) -> Option<Structure> {
    let mut catches = Vec::new();
    let mut cleanup = None;
    for clause in chain {
        if clause.filter < 0 {
            return None;
        }
        if clause.filter == 0 {
            cleanup = Some(0);
            continue;
        }
        if clause.catch_all {
            catches.push(("...".to_owned(), clause.filter));
            continue;
        }
        let body = clause.type_name.as_deref()?;
        let body = body.strip_prefix('*').unwrap_or(body);
        // The table names the type, not whether the clause takes it by
        // value or by reference, nor its const: `/*?*/`.
        let name = crate::classes::demangle::itanium_type(body)?;
        catches.push((format!("{name} /*?*/"), clause.filter));
    }
    (!catches.is_empty()).then(|| Structure {
        catches,
        cleanup,
        routine: format!("landing_pad_{pad:x}"),
        any_only,
    })
}

impl Region {
    /// How the text names the region: `try region 2`.
    pub(crate) fn name(&self) -> String {
        format!("{} region {}", self.keyword, self.number)
    }
}

/// Number regions from 1 in the order of their lowest address.
fn numbered(mut regions: Vec<Region>) -> Vec<Region> {
    regions.retain(|region| region.ranges.iter().any(|range| range.start < range.end));
    regions.sort_by_key(|region| {
        region
            .ranges
            .iter()
            .map(|range| range.start)
            .min()
            .unwrap_or(u64::MAX)
    });
    for (index, region) in regions.iter_mut().enumerate() {
        region.number = index + 1;
    }
    regions
}

/// The four little-endian words of a C scope record from its recorded
/// bytes: begin, end, handler (filter) and jump target RVAs.
fn scope_words(bytes: &str) -> Option<[u32; 4]> {
    if bytes.len() != 32 {
        return None;
    }
    let mut words = [0u32; 4];
    for (index, word) in words.iter_mut().enumerate() {
        let hex = bytes.get(index * 8..index * 8 + 8)?;
        let raw = u32::from_str_radix(hex, 16).ok()?;
        *word = raw.swap_bytes();
    }
    Some(words)
}

/// The regions of a PE32+ x86-64 function's handler data.
pub(crate) fn pe(cleanup: &ExceptionCleanup) -> Vec<Region> {
    let evidence = &cleanup.evidence;
    let Some(scope) = evidence.pe_scope_table.as_ref() else {
        return Vec::new();
    };
    let mut regions = Vec::new();
    if let Some(fh4) = &scope.fh4 {
        // The catches of one try block share its guarded ranges.
        let mut blocks: Vec<(Vec<Range<u64>>, Vec<String>)> = Vec::new();
        for catch in &fh4.catch_continuations {
            let text = format!(
                "sub_{:x} for {} (continues at exception_continuation_{:x})",
                catch.catch_function_address,
                pe_type_text(catch.clause.as_ref()),
                catch.continuation_address
            );
            match blocks
                .iter_mut()
                .find(|(ranges, _)| *ranges == catch.protected_ranges)
            {
                Some((_, handlers)) => {
                    if !handlers.contains(&text) {
                        handlers.push(text);
                    }
                }
                None => blocks.push((catch.protected_ranges.clone(), vec![text])),
            }
        }
        regions.extend(blocks.into_iter().map(|(ranges, handlers)| Region {
            number: 0,
            keyword: "try",
            ranges,
            handler: format!(
                "exceptions from its calls go to the catch funclets {}",
                listed(&handlers)
            ),
            landing_pad: None,
            structure: None,
        }));
    }
    match scope.kind.as_str() {
        "c_scope" => {
            // Rows grouped by handler: their jump target and filter.
            let mut groups: BTreeMap<(u64, Option<u32>), Vec<Range<u64>>> = BTreeMap::new();
            let mut bases = BTreeMap::new();
            for row in &evidence.call_sites {
                let Some(target) = row.landing_pad else {
                    continue;
                };
                let words = scope_words(&row.bytes);
                if let Some([_, _, _, jump]) = words {
                    bases.insert(target, target.wrapping_sub(u64::from(jump)));
                }
                groups
                    .entry((target, words.map(|words| words[2])))
                    .or_default()
                    .push(row.protected_start..row.protected_end);
            }
            for ((target, filter), ranges) in groups {
                let filter = match (filter, bases.get(&target)) {
                    (Some(1), _) => "1".to_owned(),
                    (Some(filter), Some(base)) => {
                        format!("filter sub_{:x}", base.wrapping_add(u64::from(filter)))
                    }
                    _ => "a filter not read".to_owned(),
                };
                regions.push(Region {
                    number: 0,
                    keyword: "__try",
                    ranges,
                    handler: format!(
                        "__except ({filter}) continues at exception_continuation_{target:x}"
                    ),
                    landing_pad: None,
                    structure: None,
                });
            }
            let mut finals: BTreeMap<u64, Vec<Range<u64>>> = BTreeMap::new();
            for row in &scope.termination_callbacks {
                finals
                    .entry(row.callback_address)
                    .or_default()
                    .push(row.protected_start..row.protected_end);
            }
            regions.extend(finals.into_iter().map(|(callback, ranges)| Region {
                number: 0,
                keyword: "__try",
                ranges,
                handler: format!("__finally sub_{callback:x}"),
                landing_pad: None,
                structure: None,
            }));
        }
        "fh3_catch" => {
            let mut groups: BTreeMap<u64, Vec<Range<u64>>> = BTreeMap::new();
            for row in &evidence.call_sites {
                if let Some(target) = row.landing_pad {
                    groups
                        .entry(target)
                        .or_default()
                        .push(row.protected_start..row.protected_end);
                }
            }
            regions.extend(groups.into_iter().map(|(target, ranges)| Region {
                number: 0,
                keyword: "try",
                ranges,
                handler: format!(
                    "exceptions from its calls go to an FH3 catch of any type that continues at exception_continuation_{target:x}"
                ),
                landing_pad: None,
                structure: None,
            }));
        }
        _ => {}
    }
    numbered(regions)
}

/// The regions of `graph`'s exception tables, for an x86-64 ELF or PE32+
/// function.
pub(crate) fn of(graph: &FunctionGraph) -> Vec<Region> {
    if graph.architecture != "x86_64" {
        return Vec::new();
    }
    let Some(cleanup) = graph.exception_cleanup.as_deref() else {
        return Vec::new();
    };
    let evidence = &cleanup.evidence;
    if evidence.go_recovery.is_some() || evidence.macho_lsda_type_table.is_some() {
        return Vec::new();
    }
    match graph.format.as_str() {
        "elf" if evidence.lsda_address.is_some() && evidence.pe_scope_table.is_none() => {
            elf(cleanup)
        }
        "pe" if evidence.lsda_address.is_none() => pe(cleanup),
        _ => Vec::new(),
    }
}

/// What a line's text opens and closes: the net change of brace depth and
/// the lowest depth reached within it, relative to its start. String and
/// character literals and comments are skipped.
fn braces(text: &str) -> (i64, i64) {
    let bytes = text.as_bytes();
    let (mut depth, mut lowest) = (0i64, 0i64);
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'/' if bytes.get(at + 1) == Some(&b'/') => break,
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at = text[at + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |end| at + 2 + end + 2);
                continue;
            }
            quote @ (b'"' | b'\'') => {
                at += 1;
                while at < bytes.len() && bytes[at] != quote {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                lowest = lowest.min(depth);
            }
            _ => {}
        }
        at += 1;
    }
    (depth, lowest)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Label {
    None,
    /// `case ...:` or `default:`
    Case,
    /// A `goto` target.
    Goto,
}

fn label(text: &str) -> Label {
    let text = text.trim();
    let Some(head) = text.strip_suffix(':') else {
        return Label::None;
    };
    if head == "default" || head.starts_with("case ") {
        Label::Case
    } else if !head.is_empty()
        && head
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        Label::Goto
    } else {
        Label::None
    }
}

struct Shape {
    /// Brace depth before each line.
    depth: Vec<i64>,
    net: Vec<i64>,
    lowest: Vec<i64>,
    label: Vec<Label>,
    calls: Vec<Vec<u64>>,
}

impl Shape {
    fn of(lines: &[SourceLine]) -> Self {
        let mut shape = Shape {
            depth: Vec::with_capacity(lines.len()),
            net: Vec::with_capacity(lines.len()),
            lowest: Vec::with_capacity(lines.len()),
            label: Vec::with_capacity(lines.len()),
            calls: Vec::with_capacity(lines.len()),
        };
        let mut depth = 0;
        for line in lines {
            let (net, lowest) = braces(&line.text);
            shape.depth.push(depth);
            shape.net.push(net);
            shape.lowest.push(lowest);
            shape.label.push(label(&line.text));
            shape.calls.push(
                line.call_sites
                    .iter()
                    .map(|site| site.source.address)
                    .collect(),
            );
            depth += net;
        }
        shape
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Inside,
    Outside,
    Neutral,
}

/// Where one region's markers go: an enclosed run of lines, or one line.
#[derive(Clone, Copy)]
struct Placement {
    region: usize,
    start: usize,
    end: usize,
    single: bool,
    /// The lines are whole statements: a run `balanced` found.
    whole: bool,
    /// Lines without a call were taken in before the first call: the region
    /// may begin behind them.
    early: bool,
}

/// The smallest run of whole statements containing lines `a..=b`, if one
/// exists without an `Outside` line, a goto label, a case label of its own
/// block or a line outside every routine.
fn balanced(shape: &Shape, roles: &[Role], a: usize, b: usize) -> Option<(usize, usize)> {
    let (mut start, mut end) = (a, b);
    let count = shape.depth.len();
    loop {
        let base = shape.depth[start];
        if base <= 0 {
            return None;
        }
        let mut depth = base;
        let mut dips = false;
        for line in start..=end {
            if depth + shape.lowest[line] < base {
                dips = true;
                break;
            }
            depth += shape.net[line];
        }
        if dips {
            start = start.checked_sub(1)?;
            continue;
        }
        if depth > base {
            end += 1;
            if end >= count {
                return None;
            }
            continue;
        }
        let clean = (start..=end).all(|line| {
            roles[line] != Role::Outside
                && shape.label[line] != Label::Goto
                && !(shape.label[line] == Label::Case && shape.depth[line] == base)
        });
        return clean.then_some((start, end));
    }
}

/// The placements of one region's markers.
fn place(shape: &Shape, region: &Region, index: usize) -> Vec<Placement> {
    let inside = |address: &u64| region.ranges.iter().any(|range| range.contains(address));
    let roles: Vec<Role> = shape
        .calls
        .iter()
        .map(|calls| {
            if calls.is_empty() {
                Role::Neutral
            } else if calls.iter().all(inside) {
                Role::Inside
            } else {
                Role::Outside
            }
        })
        .collect();
    // Runs of inside lines with nothing between them that a run must not
    // hold.
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut open: Option<(usize, usize)> = None;
    for (line, &role) in roles.iter().enumerate() {
        let barrier =
            role == Role::Outside || shape.label[line] != Label::None || shape.depth[line] <= 0;
        if barrier {
            groups.extend(open.take());
        }
        if role == Role::Inside {
            open = Some(match open {
                Some((first, _)) => (first, line),
                None => (line, line),
            });
        }
    }
    groups.extend(open);
    let mut placements = Vec::new();
    for (first, last) in groups {
        match balanced(shape, &roles, first, last) {
            Some((start, end)) => placements.push(Placement {
                region: index,
                start,
                end,
                single: start == end,
                whole: true,
                early: start < first,
            }),
            None => placements.extend(
                (first..=last)
                    .filter(|&line| roles[line] == Role::Inside)
                    .map(|line| Placement {
                        region: index,
                        start: line,
                        end: line,
                        single: true,
                        whole: false,
                        early: false,
                    }),
            ),
        }
    }
    placements
}

/// A declaration printed as one statement: `uint64_t v1 = f();` or
/// `bool v2;`. Byte offsets into the line's text.
#[derive(Clone, Copy)]
struct Declaration {
    indent: usize,
    name_start: usize,
    name_end: usize,
    /// Where the line's text ends the declarator: the ` = ` of an
    /// initializer, or the `;`.
    head_end: usize,
    initialized: bool,
}

const NOT_TYPES: [&str; 16] = [
    "return", "else", "goto", "case", "do", "if", "while", "for", "switch", "break", "continue",
    "try", "catch", "throw", "delete", "new",
];

/// The declaration a line prints, if it is one.
fn declaration(line: &SourceLine) -> Option<Declaration> {
    let text = line.text.as_str();
    let indent = text.len() - text.trim_start().len();
    let rest = text[indent..].strip_suffix(';')?;
    let (head_end, initialized) = match rest.find(" = ") {
        Some(at) => (indent + at, true),
        None => (indent + rest.len(), false),
    };
    let head = &text[indent..head_end];
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let name_start = indent
        + head
            .bytes()
            .rposition(|byte| !word(byte))
            .map_or(0, |at| at + 1);
    let name = &text[name_start..head_end];
    let ty = text[indent..name_start].trim_end();
    let fits = !name.is_empty()
        && !name.as_bytes()[0].is_ascii_digit()
        && !ty.is_empty()
        && ty
            .bytes()
            .all(|byte| word(byte) || matches!(byte, b':' | b'*' | b' '))
        && ty.as_bytes()[0].is_ascii_alphabetic()
        && !NOT_TYPES.contains(&ty.split([' ', '*']).next().unwrap_or_default());
    if !fits {
        return None;
    }
    // The emitter's tokens, when the line has them, must agree: a type
    // first, the declared name a local.
    if !line.tokens.is_empty() {
        let kind_at = |at: usize| {
            line.tokens
                .iter()
                .find(|token| token.start as usize == at && token.len > 0)
                .map(|token| token.kind)
        };
        if kind_at(indent) != Some(TokenKind::Type) || kind_at(name_start) != Some(TokenKind::Local)
        {
            return None;
        }
    }
    Some(Declaration {
        indent,
        name_start,
        name_end: head_end,
        head_end,
        initialized,
    })
}

/// Whether `name` is a whole word of `text`.
fn names(text: &str, name: &str) -> bool {
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let bytes = text.as_bytes();
    text.match_indices(name).any(|(at, _)| {
        (at == 0 || !word(bytes[at - 1]))
            && bytes.get(at + name.len()).is_none_or(|&byte| !word(byte))
    })
}

/// The declarations among the statements of the run `start..=end` that
/// the rest of its routine reads: a `try` block would end their scope, so
/// they are declared before it. `None` when a statement that begins with a
/// type cannot be read as a declaration.
fn hoisted(lines: &[SourceLine], shape: &Shape, start: usize, end: usize) -> Option<Vec<usize>> {
    let base = shape.depth[start];
    // The rest of the routine: up to the line that closes it.
    let mut close = end + 1;
    while close < lines.len() && shape.depth[close] + shape.net[close] > 0 {
        close += 1;
    }
    let after = &lines[end + 1..(close + 1).min(lines.len())];
    let mut found = Vec::new();
    for (line, statement) in lines.iter().enumerate().take(end + 1).skip(start) {
        if shape.depth[line] != base {
            continue;
        }
        let Some(declared) = declaration(statement) else {
            let typed = statement
                .tokens
                .iter()
                // An empty token only cites an instruction.
                .find(|token| token.len > 0)
                .is_some_and(|token| token.kind == TokenKind::Type);
            if typed {
                return None;
            }
            continue;
        };
        let name = &statement.text[declared.name_start..declared.name_end];
        if after.iter().any(|later| names(&later.text, name)) {
            found.push(line);
        }
    }
    Some(found)
}

/// Whether the handler the routine `name` begins can go on: a `return`,
/// a rethrow or a jump back into the function's body
/// (`__continue_in_body`) in it or in the routines it continues in. A catch of any
/// type whose handler cannot is also what a compiler makes to end an
/// exception in std::terminate. `None` when the text does not show the
/// routine.
fn handler_goes_on(lines: &[SourceLine], shape: &Shape, name: &str) -> Option<bool> {
    let body = |name: &str| {
        let header = format!(" {name}() {{");
        let at = (0..lines.len())
            .find(|&line| shape.depth[line] == 0 && lines[line].text.ends_with(&header))?;
        Some(
            (at + 1..lines.len())
                .take_while(|&line| shape.depth[line] + shape.net[line] > 0)
                .collect::<Vec<usize>>(),
        )
    };
    let first = body(name)?;
    let mut pending = vec![first];
    let mut seen = vec![name.to_owned()];
    while let Some(lines_of) = pending.pop() {
        for line in lines_of {
            let text = lines[line].text.trim();
            if text.starts_with("return")
                || text.contains("__cxa_rethrow(")
                || text.starts_with("__continue_in_body(")
            {
                return Some(true);
            }
            if let Some(next) = text
                .find("__continue_in(")
                .and_then(|at| text[at + "__continue_in(".len()..].split(')').next())
                && !seen.iter().any(|done| done == next)
                && seen.len() < MAX_NAMED
            {
                seen.push(next.to_owned());
                pending.extend(body(next));
            }
        }
    }
    Some(false)
}

/// `line` moved right by `by` bytes, its tokens with it.
fn indented(mut line: SourceLine, by: usize) -> SourceLine {
    if by > 0 {
        line.text.insert_str(0, &" ".repeat(by));
        for token in &mut line.tokens {
            token.start += by as u32;
        }
    }
    line
}

/// A declaration split for a `try` block: the declaration alone, indented
/// `outer`, and the assignment its initializer makes, indented `inner`.
fn split(line: SourceLine, declared: Declaration, outer: usize, inner: usize) -> [SourceLine; 2] {
    let head = &line.text[declared.indent..declared.head_end];
    let mut alone = super::pe_catch::comment(format!("{}{head};", " ".repeat(outer)));
    alone.tokens = line
        .tokens
        .iter()
        .filter(|token| token.start as usize + usize::from(token.len) <= declared.name_end)
        .cloned()
        .map(|mut token| {
            token.start = token.start - declared.indent as u32 + outer as u32;
            token
        })
        .collect();
    let mut assignment = line;
    assignment.text = format!(
        "{}{}",
        " ".repeat(inner),
        &assignment.text[declared.name_start..]
    );
    assignment.tokens = assignment
        .tokens
        .into_iter()
        .filter(|token| token.start as usize >= declared.name_start)
        .map(|mut token| {
            token.start = token.start - declared.name_start as u32 + inner as u32;
            token
        })
        .collect();
    [alone, assignment]
}

/// Mark the regions in `lines`, within the text bounds. Returns false
/// (and changes nothing) when the markers would not fit.
///
/// A region whose structure the tables state, and whose calls the text
/// prints all in one run of whole statements, prints as a `try` statement
/// instead: `try {` before the run, the run indented, and after it one
/// `catch` clause per clause of the action chain, each going on in the
/// routine the clauses share with the selector it gives. Declarations the
/// rest of the routine reads are made before the `try`.
pub(crate) fn mark(
    lines: &mut Vec<SourceLine>,
    regions: &[Region],
    max_lines: usize,
    max_bytes: usize,
) -> bool {
    if regions.is_empty() {
        return true;
    }
    let shape = Shape::of(lines);
    let mut placements: Vec<Placement> = Vec::new();
    for (index, region) in regions.iter().enumerate() {
        for placement in place(&shape, region, index) {
            // A run that crosses another region's run is marked line by
            // line instead.
            let crosses = !placement.single
                && placements.iter().any(|other| {
                    !other.single
                        && other.start < placement.start
                        && placement.start <= other.end
                        && other.end < placement.end
                        || !other.single
                            && placement.start < other.start
                            && other.start <= placement.end
                            && placement.end < other.end
                });
            if crosses {
                let inside =
                    |address: &u64| region.ranges.iter().any(|range| range.contains(address));
                placements.extend((placement.start..=placement.end).filter_map(|line| {
                    (!shape.calls[line].is_empty() && shape.calls[line].iter().all(inside))
                        .then_some(Placement {
                            region: index,
                            start: line,
                            end: line,
                            single: true,
                            whole: false,
                            early: false,
                        })
                }));
            } else {
                placements.push(placement);
            }
        }
    }
    if placements.is_empty() {
        return true;
    }
    // The placements that print as `try` statements, with the lines of
    // their declarations to make before them.
    let mut tries: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, region) in regions.iter().enumerate() {
        let Some(structure) = &region.structure else {
            continue;
        };
        let mut own = placements
            .iter()
            .enumerate()
            .filter(|(_, placement)| placement.region == index);
        let (Some((at, placement)), None) = (own.next(), own.next()) else {
            continue;
        };
        if !placement.whole {
            continue;
        }
        let inside = |address: &u64| region.ranges.iter().any(|range| range.contains(address));
        let elsewhere = (0..lines.len()).any(|line| {
            !(placement.start..=placement.end).contains(&line)
                && shape.calls[line].iter().any(inside)
        });
        if elsewhere {
            continue;
        }
        match handler_goes_on(lines, &shape, &structure.routine) {
            None => continue,
            Some(false) if structure.any_only => continue,
            Some(_) => {}
        }
        if let Some(declared) = hoisted(lines, &shape, placement.start, placement.end) {
            tries.insert(at, declared);
        }
    }
    // How far each line moves right: four columns per `try` holding it.
    let mut shift = vec![0usize; lines.len()];
    for &at in tries.keys() {
        let placement = placements[at];
        for moved in &mut shift[placement.start..=placement.end] {
            *moved += 4;
        }
    }
    // The declarations made before a `try`, by line.
    let declared: BTreeMap<usize, usize> = tries
        .iter()
        .flat_map(|(&at, lines)| lines.iter().map(move |&line| (line, at)))
        .collect();
    type Inserted = BTreeMap<usize, Vec<(usize, usize, Vec<SourceLine>)>>;
    let mut before: Inserted = BTreeMap::new();
    let mut after: Inserted = BTreeMap::new();
    for (at, placement) in placements.iter().enumerate() {
        let region = &regions[placement.region];
        let own =
            lines[placement.start].text.len() - lines[placement.start].text.trim_start().len();
        let structured = tries.contains_key(&at);
        // The columns of the `try` statements around the placement.
        let outer = shift[placement.start] - if structured { 4 } else { 0 };
        let indent = " ".repeat(own + outer);
        let (keyword, number) = (region.keyword, region.number);
        let span = placement.end - placement.start;
        let comment = |text: String| vec![super::pe_catch::comment(text)];
        if let (true, Some(structure)) = (structured, &region.structure) {
            let mut opening: Vec<SourceLine> = tries[&at]
                .iter()
                .filter_map(|&line| {
                    let declared = declaration(&lines[line])?;
                    Some(if declared.initialized {
                        let [alone, _] =
                            split(lines[line].clone(), declared, own + outer, own + outer);
                        alone
                    } else {
                        indented(lines[line].clone(), outer)
                    })
                })
                .collect();
            opening.push(super::pe_catch::comment(format!(
                "{indent}try {{ // {keyword} region {number}"
            )));
            before.entry(placement.start).or_default().push((
                usize::MAX - 1 - span,
                number,
                opening,
            ));
            let mut closing = Vec::new();
            for (caught, selector) in &structure.catches {
                closing.push(format!("{indent}}} catch ({caught}) {{"));
                closing.push(format!(
                    "{indent}    __continue_in({}); // rdx = {selector}",
                    structure.routine
                ));
            }
            closing.push(match structure.cleanup {
                Some(selector) => format!(
                    "{indent}}} // any other exception goes on in {} with rdx = {selector}: cleanups, then unwinding goes on",
                    structure.routine
                ),
                None => format!("{indent}}}"),
            });
            after.entry(placement.end).or_default().push((
                span,
                number,
                closing.into_iter().map(super::pe_catch::comment).collect(),
            ));
        } else if placement.single {
            // After every run that begins on the line.
            before.entry(placement.start).or_default().push((
                usize::MAX,
                number,
                comment(format!(
                    "{indent}// {keyword} region {number} covers the calls of the next line: {}",
                    region.handler
                )),
            ));
        } else {
            // Outer runs open first and close last.
            before.entry(placement.start).or_default().push((
                usize::MAX - 1 - span,
                number,
                comment(format!(
                    "{indent}// {keyword} region {number} {}: {}",
                    if placement.early {
                        "covers the calls up to its end"
                    } else {
                        "begins"
                    },
                    region.handler
                )),
            ));
            after.entry(placement.end).or_default().push((
                span,
                number,
                comment(format!("{indent}// {keyword} region {number} ends")),
            ));
        }
    }
    let inserted = || before.values().chain(after.values()).flatten();
    let added: usize = inserted().map(|(_, _, group)| group.len()).sum::<usize>()
        - declared
            .keys()
            .filter(|&&line| declaration(&lines[line]).is_some_and(|d| !d.initialized))
            .count();
    let bytes: usize = lines
        .iter()
        .zip(&shift)
        .map(|(line, moved)| line.text.len() + 1 + moved)
        .chain(
            inserted()
                .flat_map(|(_, _, group)| group)
                .map(|line| line.text.len() + 1),
        )
        .sum();
    if lines.len() + added >= max_lines || bytes >= max_bytes {
        return false;
    }
    let old = std::mem::take(lines);
    lines.reserve(old.len() + added);
    for (index, line) in old.into_iter().enumerate() {
        if let Some(mut marks) = before.remove(&index) {
            marks.sort_by_key(|(order, number, _)| (*order, *number));
            lines.extend(marks.into_iter().flat_map(|(_, _, group)| group));
        }
        let moved = shift[index];
        match (declared.get(&index), declaration(&line)) {
            (Some(_), Some(found)) if found.initialized => {
                let own = found.indent;
                let [_, assignment] = split(line, found, own, own + moved);
                lines.push(assignment);
            }
            // Declared before the `try` as it was.
            (Some(_), Some(_)) => {}
            _ => lines.push(indented(line, moved)),
        }
        if let Some(mut marks) = after.remove(&index) {
            marks.sort_by_key(|(order, number, _)| (*order, std::cmp::Reverse(*number)));
            lines.extend(marks.into_iter().flat_map(|(_, _, group)| group));
        }
    }
    true
}

#[cfg(test)]
#[path = "try_regions_tests.rs"]
mod tests;
