//! Read-time variable names inferred from evidence in the text.
//!
//! The stored pseudocode numbers its locals (`v1`, `v2`, ...) and names
//! parameters by their registers. This layer shows a name where the
//! function itself says what a variable is, and only then:
//!
//! - **argument**: the variable is passed, whole, as a named parameter of
//!   a library function whose prototype typed it (the decompilation's
//!   `library_types` lists the variable with a row of the prototype
//!   database as its source and the function among its callees). Every such call
//!   agrees on the name; generic names (`s`, `p`, `x`, `arg`, single
//!   letters) say nothing and are ignored. A parameter register is named
//!   only when the function never assigns it.
//! - **result**: the variable's only assignment is the result of one of a
//!   few well-known library calls (`strlen` gives `len`, `fopen` `fp`,
//!   `socket` `sock`, ...), typed by the prototype in the same way.
//! - **loop_counter**: the variable is the integer counter of a `for` loop
//!   that starts at a constant and is stepped by one, assigned nowhere but
//!   in the loop's header: `i`, `j`, `k` by how many such loops enclose it.
//!
//! Sources rank in that order; a variable whose arguments disagree falls
//! to the next source. A name is a C identifier that is no keyword, type,
//! register or name zword generates, and is unique in the function (`_2`,
//! `_3` in first-use order). Nothing is stored: annotation keys, pins and
//! paging stay on the stored identifiers, which the answer's `names` lists
//! beside each name. A variable the user named (annotations) keeps that
//! name, and a variable another read-time layer already rewrote on the
//! page (the class layer's `this`, a saved signature's parameter names) is
//! left as that layer shows it.
//!
//! Names are inferred from the whole function, so every page of it shows
//! the same names.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use serde_json::{Value, json};

use crate::decompile::{
    SourceLine,
    library_types::LibraryTypes,
    protos::{self, Family},
    tokens::{EntityRef, TokenKind},
};
use crate::types::present::READ_IN_PLACE;

/// Names listed in an answer.
const MAX_LISTED: usize = 64;
/// Loop counter names by nesting.
const COUNTERS: [&str; 3] = ["i", "j", "k"];

pub const NOTE: &str = "Variable names inferred at read time: from the named parameter of a library prototype a variable is passed as (argument), from the result of a well-known library call (result), or i, j, k for the counter of a for loop stepped by one (loop_counter). was is the stored identifier, which annotation keys use. zword decompile --no-names and sweep-export --no-names (or annotations off) show the stored identifiers.";

/// What a name was inferred from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Passed as parameter `index` (from 0), declared `declared`, of
    /// `callee`, in `calls` calls.
    Argument {
        callee: String,
        index: usize,
        declared: String,
        calls: usize,
    },
    /// The result of `callee`.
    Result { callee: String },
    /// The counter of a `for` loop inside `depth` other counted loops.
    LoopCounter { depth: usize },
}

/// One inferred name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inferred {
    /// The stored identifier.
    pub was: String,
    pub name: String,
    pub source: Source,
}

impl Inferred {
    pub fn row(&self) -> Value {
        let mut row = json!({"name": self.name, "was": self.was});
        match &self.source {
            Source::Argument {
                callee,
                index,
                declared,
                calls,
            } => {
                row["source"] = json!("argument");
                row["callee"] = json!(callee);
                row["parameter"] = json!(index + 1);
                row["declared"] = json!(declared);
                if *calls > 1 {
                    row["calls"] = json!(calls);
                }
            }
            Source::Result { callee } => {
                row["source"] = json!("result");
                row["callee"] = json!(callee);
            }
            Source::LoopCounter { depth } => {
                row["source"] = json!("loop_counter");
                row["depth"] = json!(depth);
            }
        }
        row
    }
}

/// The name the result of a well-known library function takes, by the
/// prototype's symbol.
fn result_name(symbol: &str) -> Option<&'static str> {
    Some(match symbol {
        "strlen" | "strnlen" | "wcslen" | "wcsnlen" | "lstrlenA" | "lstrlenW" => "len",
        "malloc" | "calloc" | "realloc" | "aligned_alloc" | "HeapAlloc" | "HeapReAlloc"
        | "LocalAlloc" | "GlobalAlloc" | "VirtualAlloc" | "CoTaskMemAlloc" => "mem",
        "fopen" | "fopen64" | "fdopen" | "freopen" | "tmpfile" | "popen" | "_wfopen"
        | "_fdopen" => "fp",
        "open" | "open64" | "openat" | "openat64" | "creat" | "creat64" | "dup" | "_open"
        | "_wopen" | "eventfd" | "epoll_create" | "epoll_create1" | "inotify_init"
        | "inotify_init1" | "memfd_create" | "timerfd_create" | "signalfd" => "fd",
        "socket" | "accept" | "accept4" | "WSASocketA" | "WSASocketW" => "sock",
        "GetLastError" | "WSAGetLastError" => "err",
        "CreateFileA" | "CreateFileW" | "CreateFile2" => "hFile",
        "LoadLibraryA" | "LoadLibraryW" | "LoadLibraryExA" | "LoadLibraryExW"
        | "GetModuleHandleA" | "GetModuleHandleW" => "hModule",
        "GetProcAddress" | "dlsym" => "proc",
        "dlopen" => "handle",
        "opendir" | "fdopendir" => "dir",
        "getenv" | "secure_getenv" => "value",
        "getpid" | "fork" | "vfork" => "pid",
        "CreateThread" | "_beginthreadex" => "hThread",
        "CreateEventA" | "CreateEventW" | "CreateEventExA" | "CreateEventExW" => "hEvent",
        "CreateMutexA" | "CreateMutexW" | "CreateMutexExA" | "CreateMutexExW" => "hMutex",
        "OpenProcess" => "hProcess",
        "GetProcessHeap" | "HeapCreate" => "hHeap",
        "RegOpenKeyExA" | "RegOpenKeyExW" | "RegCreateKeyExA" | "RegCreateKeyExW" => "status",
        "strcmp" | "strncmp" | "strcasecmp" | "strncasecmp" | "memcmp" | "wcscmp" | "wcsncmp"
        | "_stricmp" | "_strnicmp" | "_wcsicmp" | "_wcsnicmp" | "lstrcmpA" | "lstrcmpW"
        | "lstrcmpiA" | "lstrcmpiW" => "cmp",
        _ => return None,
    })
}

/// Names a declaration gives that say nothing about the value.
fn generic(name: &str) -> bool {
    name.len() <= 1
        || matches!(
            name,
            "arg" | "args" | "argp" | "ptr" | "val" | "value" | "unused" | "reserved" | "data"
        )
        || name
            .strip_prefix('a')
            .or_else(|| name.strip_prefix("arg"))
            .or_else(|| name.strip_prefix('p'))
            .or_else(|| name.strip_prefix('x'))
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

/// C and C++ words and type names a variable must not be called, beyond
/// what [`crate::annotations::validate_variable_name`] refuses.
const MORE_RESERVED: &[&str] = &[
    "this",
    "new",
    "delete",
    "class",
    "namespace",
    "operator",
    "template",
    "typename",
    "private",
    "public",
    "protected",
    "virtual",
    "friend",
    "explicit",
    "mutable",
    "nullptr",
    "NULL",
    "size_t",
    "ssize_t",
    "intptr_t",
    "uintptr_t",
    "wchar_t",
    "char16_t",
    "char32_t",
    "restrict",
    "asm",
    "try",
    "catch",
    "throw",
    "using",
    "export",
    "alignas",
    "alignof",
    "decltype",
    "noexcept",
    "static_assert",
    "thread_local",
    "constexpr",
    "and",
    "or",
    "not",
    "xor",
    "bitand",
    "bitor",
    "compl",
    "main",
    "errno",
    "stdin",
    "stdout",
    "stderr",
];

/// Whether `name` is a register name of x86-64 or AArch64, as zword names
/// parameters and register values.
pub fn register_name(name: &str) -> bool {
    const X86: &[&str] = &[
        "rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rbp", "rsp", "rip", "eax", "ebx", "ecx", "edx",
        "esi", "edi", "ebp", "esp", "ax", "bx", "cx", "dx", "si", "di", "al", "bl", "cl", "dl",
        "sil", "dil", "fs", "gs", "cs", "ds", "es", "ss", "lr", "sp", "fp", "pc", "xzr", "wzr",
        "nzcv",
    ];
    if X86.contains(&name) {
        return true;
    }
    let numbered = |prefix: &str, suffixes: &[&str]| {
        name.strip_prefix(prefix).is_some_and(|rest| {
            let digits = rest.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            let suffix = &rest[digits.len()..];
            !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
                && suffixes.contains(&suffix)
        })
    };
    numbered("r", &["", "d", "w", "b"])
        || numbered("xmm", &[""])
        || numbered("ymm", &[""])
        || numbered("zmm", &[""])
        || numbered("st", &[""])
        || numbered("x", &[""])
        || numbered("w", &[""])
        || numbered("v", &[""])
        || numbered("q", &[""])
        || numbered("d", &[""])
        || numbered("s", &[""])
}

/// Whether a stored identifier is one this layer may name: a numbered
/// local, or a parameter named by its register.
fn nameable(text: &str, kind: TokenKind) -> bool {
    match kind {
        TokenKind::Local => text
            .strip_prefix('v')
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())),
        TokenKind::Param => register_name(text),
        _ => false,
    }
}

/// Whether `name` may be shown as a variable's name at all.
pub(crate) fn acceptable(name: &str) -> bool {
    crate::annotations::validate_variable_name(name).is_ok()
        && !MORE_RESERVED.contains(&name)
        && !register_name(name)
        && !name.starts_with("local_")
        && !name.starts_with("home_")
        && !name.starts_with("field_")
}

// ---------------------------------------------------------------------------
// Lexing: the code of a line, outside string and character literals and
// comments.
// ---------------------------------------------------------------------------

fn ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The identifiers of a line's code, as byte ranges, in order. String and
/// character literals, comments and numbers are skipped.
pub fn identifiers(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        match byte {
            b'"' | b'\'' => {
                at += 1;
                while at < bytes.len() && bytes[at] != byte {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => break,
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at = text[at + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |end| at + 2 + end + 2);
            }
            b'0'..=b'9' => {
                while at < bytes.len() && (ident_byte(bytes[at]) || bytes[at] == b'.') {
                    at += 1;
                }
            }
            _ if byte.is_ascii_alphabetic() || byte == b'_' => {
                let start = at;
                while at < bytes.len() && ident_byte(bytes[at]) {
                    at += 1;
                }
                out.push(start..at);
            }
            _ => at += 1,
        }
    }
    out
}

/// How many times `name` stands in the code of `text`.
fn occurrences(text: &str, name: &str) -> usize {
    identifiers(text)
        .into_iter()
        .filter(|range| &text[range.clone()] == name)
        .count()
}

/// The end of the bracketed group that opens at `open` (`(`, `[` or `{`),
/// skipping literals and comments, with the ranges of its top-level parts
/// split at `separator`.
pub(crate) fn group(text: &str, open: usize, separator: u8) -> Option<(usize, Vec<Range<usize>>)> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut at = open;
    let mut parts = Vec::new();
    let mut start = open + 1;
    while at < bytes.len() {
        let byte = bytes[at];
        match byte {
            b'"' | b'\'' => {
                at += 1;
                while at < bytes.len() && bytes[at] != byte {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at = text[at + 2..].find("*/").map(|end| at + 2 + end + 1)?;
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    parts.push(start..at);
                    return Some((at, parts));
                }
            }
            _ if byte == separator && depth == 1 => {
                parts.push(start..at);
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// `text` without leading and trailing blanks and `/*...*/` comments; the
/// flag says whether a comment was `/*?*/` (an argument the call may not
/// take).
pub(crate) fn bare(text: &str, range: Range<usize>) -> (Range<usize>, bool) {
    let (mut start, mut end) = (range.start, range.end);
    let mut doubtful = false;
    loop {
        let part = &text[start..end];
        let trimmed = part.trim_start();
        start += part.len() - trimmed.len();
        let part = &text[start..end];
        let trimmed = part.trim_end();
        end = start + trimmed.len();
        let part = &text[start..end];
        if part.starts_with("/*")
            && let Some(close) = part.find("*/")
        {
            doubtful |= &part[..close + 2] == "/*?*/";
            start += close + 2;
            continue;
        }
        if part.ends_with("*/")
            && let Some(open) = part.rfind("/*")
        {
            doubtful |= &part[open..] == "/*?*/";
            end = start + open;
            continue;
        }
        return (start..end, doubtful);
    }
}

// ---------------------------------------------------------------------------
// Evidence from the stored lines.
// ---------------------------------------------------------------------------

/// One stored identifier's occurrences and definitions.
#[derive(Debug, Default)]
struct Var {
    /// Kind and entity of the first token; `mixed` when another token
    /// spelled the same differs.
    kind: Option<TokenKind>,
    entity: Option<EntityRef>,
    mixed: bool,
    tokens: usize,
    /// Assignments, increments, address-taking and call results written
    /// to it, anywhere.
    defs: usize,
    /// Of those, the ones in the header of a counted `for` loop.
    header_defs: usize,
    /// A declaration gives it an integer type.
    integer: bool,
    /// Calls it is passed to whole: (callee as printed, argument index,
    /// argument count).
    arguments: Vec<(String, usize, usize)>,
    /// Callees whose result is assigned to it as a whole statement.
    results: Vec<String>,
    /// The nesting depth of the counted loop it counts.
    counter: Option<usize>,
    counter_loops: usize,
}

fn integer_type(text: &str) -> bool {
    let fixed = |prefix: &str| {
        text.strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix("_t"))
            .is_some_and(|bits| matches!(bits, "8" | "16" | "32" | "64"))
    };
    fixed("int")
        || fixed("uint")
        || matches!(
            text,
            "int"
                | "unsigned int"
                | "unsigned"
                | "long"
                | "unsigned long"
                | "long long"
                | "unsigned long long"
                | "size_t"
                | "ssize_t"
                | "DWORD"
                | "UINT"
                | "ULONG"
                | "LONG"
                | "INT"
                | "SIZE_T"
                | "ULONG_PTR"
                | "DWORD64"
                | "ULONGLONG"
                | "LONGLONG"
        )
}

/// Whether the identifier at `start..end` of `text` is written: assigned
/// (not compared) or incremented where a statement or a declaration
/// starts, preceded by an increment or a unary `&` (its address is taken),
/// or written as a further call result (`&rdx=v3`). `declared` says a
/// type token stands right before it. A store through it (`*v1 = 0`,
/// `*(T*)v1 = 0`, `v1[2] = 0`) is not a write of it.
pub(crate) fn written(text: &str, start: usize, end: usize, declared: bool) -> bool {
    let before = &text[..start];
    let trimmed = before.trim_end();
    if trimmed.ends_with("++") || trimmed.ends_with("--") {
        return true;
    }
    if let Some(rest) = trimmed.strip_suffix('&')
        && !rest.ends_with('&')
    {
        // Unary: not after an operand, and not the end of `&&`.
        let last = rest.trim_end().bytes().last();
        if !last.is_some_and(|b| ident_byte(b) || b == b')' || b == b']') {
            return true;
        }
    }
    // `&register=var`: an `=` directly after a name, directly before.
    if let Some(rest) = before.strip_suffix('=')
        && rest.bytes().last().is_some_and(ident_byte)
    {
        return true;
    }
    let after = text[end..].trim_start();
    let assigned = (after.starts_with('=') && !after.starts_with("=="))
        || [
            "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=",
        ]
        .iter()
        .any(|op| after.starts_with(op));
    if !assigned {
        return false;
    }
    if declared {
        return true;
    }
    statement_start(trimmed)
}

/// Whether a statement (or a `for` header's part) may start after
/// `before`: at the line's start, after `{ } ; ( ,`, after `else` or
/// `do`, or after the condition of an `if`, `while` or `for`.
pub(crate) fn statement_start(before: &str) -> bool {
    let Some(&last) = before.as_bytes().last() else {
        return true;
    };
    match last {
        b'{' | b'}' | b';' | b',' | b':' => true,
        // `for (` or a call's argument list; a cast's `(` cannot come
        // right before an assigned name.
        b'(' => true,
        b')' => {
            // The condition of a statement, not a cast.
            let bytes = before.as_bytes();
            let mut depth = 0usize;
            for at in (0..bytes.len()).rev() {
                match bytes[at] {
                    b')' => depth += 1,
                    b'(' => {
                        depth -= 1;
                        if depth == 0 {
                            let head = before[..at].trim_end();
                            return ["if", "while", "for", "switch"].iter().any(|word| {
                                head.strip_suffix(word).is_some_and(|rest| {
                                    !rest.bytes().last().is_some_and(ident_byte)
                                })
                            });
                        }
                    }
                    _ => {}
                }
            }
            false
        }
        // A declaration's type (`uint64_t v1 = 0`), `else` or `do`; not
        // an operand of `return`, `case`, `goto` or `sizeof`.
        _ if ident_byte(last) => {
            let word = before
                .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .next()
                .unwrap_or("");
            !matches!(word, "return" | "case" | "goto" | "sizeof")
                && !word.as_bytes().first().is_some_and(u8::is_ascii_digit)
        }
        _ => false,
    }
}

/// A counter starts at an integer constant: a pointer walk (`for (p =
/// begin; p != end; p = p + 1)`) is printed alike, and a byte pointer is
/// not an index.
fn integer_literal(text: &str) -> bool {
    let text = text.trim();
    let hex = text
        .strip_prefix("0x")
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit()));
    hex || (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
}

/// The step of a counted loop: `x = x + 1`, `x = x + 1u`, `x = x - 1`, `x++`, `++x`,
/// `x--`, `--x`, `x += 1`, `x -= 1`; the stepped identifier.
fn step_of(text: &str) -> Option<&str> {
    let text = text.trim();
    fn name(s: &str) -> Option<&str> {
        let s = s.trim();
        (!s.is_empty() && s.bytes().all(ident_byte) && !s.as_bytes()[0].is_ascii_digit())
            .then_some(s)
    }
    if let Some(rest) = text.strip_suffix("++").or_else(|| text.strip_suffix("--")) {
        return name(rest);
    }
    if let Some(rest) = text.strip_prefix("++").or_else(|| text.strip_prefix("--")) {
        return name(rest);
    }
    for op in ["+=", "-="] {
        if let Some((left, right)) = text.split_once(op) {
            return (right.trim() == "1").then(|| name(left)).flatten();
        }
    }
    let (left, right) = text.split_once(" = ")?;
    let left = name(left)?;
    // `x = x + 1u` of an `int32_t x`.
    let right = right.trim();
    let right = right
        .strip_suffix("1u")
        .map_or(right, |_| &right[..right.len() - 1]);
    let rest = right
        .strip_suffix(" + 1")
        .or_else(|| right.strip_suffix(" - 1"))?;
    (rest.trim() == left).then_some(left)
}

/// The evidence the stored lines of a whole function give.
struct Evidence {
    vars: BTreeMap<String, Var>,
    /// First-use order of the nameable identifiers.
    order: Vec<String>,
    /// Every identifier of the text.
    spelled: BTreeSet<String>,
}

fn gather(lines: &[SourceLine]) -> Evidence {
    let mut vars: BTreeMap<String, Var> = BTreeMap::new();
    let mut order = Vec::new();
    let mut spelled = BTreeSet::new();
    let mut other_kinds: BTreeSet<String> = BTreeSet::new();
    // Open braces: whether each one opens the body of a counted loop.
    let mut braces: Vec<bool> = Vec::new();
    for line in lines {
        let text = line.text.as_str();
        let mut tokens: Vec<_> = line
            .tokens
            .iter()
            .filter(|token| {
                // Empty tokens (casts the text leaves out) mark no text.
                let start = token.start as usize;
                token.len > 0 && text.get(start..start + usize::from(token.len)).is_some()
            })
            .collect();
        tokens.sort_by_key(|token| token.start);
        let span = |index: usize| {
            let token = tokens[index];
            let start = token.start as usize;
            start..start + usize::from(token.len)
        };
        for range in identifiers(text) {
            spelled.insert(text[range].to_owned());
        }
        // The header of a `for` loop: its parts.
        let indent = text.len() - text.trim_start().len();
        let header = text[indent..]
            .starts_with("for (")
            .then(|| group(text, indent + 4, b';'))
            .flatten()
            .filter(|(_, parts)| parts.len() == 3);
        let mut counter = None;
        if let Some((_, parts)) = &header
            && let Some(stepped) = step_of(&text[parts[2].clone()])
            && text[parts[0].clone()]
                .trim()
                .strip_prefix(stepped)
                .and_then(|rest| rest.strip_prefix(" = "))
                .is_some_and(integer_literal)
        {
            counter = Some(stepped.to_owned());
        }
        let header_range = header
            .as_ref()
            .map(|(close, _)| indent + 4..*close)
            .unwrap_or(0..0);
        // Declarations, `T a;`, `T a, b;` and `T a = ...;`: the type is
        // the text before the first name, which need not be a token.
        if let Some(first) = tokens
            .iter()
            .position(|token| token.kind == TokenKind::Local)
        {
            let lead = &text[indent..span(first).start];
            let ty = lead.trim();
            if lead.ends_with(' ') && integer_type(ty) {
                let mut names = vec![first];
                let mut previous = span(first).end;
                for (next, token) in tokens.iter().enumerate().skip(first + 1) {
                    let range = span(next);
                    if token.kind != TokenKind::Local || &text[previous..range.start] != ", " {
                        break;
                    }
                    names.push(next);
                    previous = range.end;
                }
                let rest = text[previous..].trim_start();
                if rest == ";" || rest.starts_with("= ") && names.len() == 1 {
                    for index in names {
                        vars.entry(text[span(index)].to_owned())
                            .or_default()
                            .integer = true;
                    }
                }
            }
        }
        for index in 0..tokens.len() {
            let token = tokens[index];
            let range = span(index);
            let word = &text[range.clone()];
            match token.kind {
                TokenKind::Local | TokenKind::Param if nameable(word, token.kind) => {}
                TokenKind::Function | TokenKind::Import => {
                    other_kinds.insert(word.to_owned());
                    if text[range.end..].starts_with('(')
                        && let Some((close, parts)) = group(text, range.end, b',')
                    {
                        call(text, &tokens, range.clone(), close, &parts, &mut vars);
                    }
                    continue;
                }
                _ => {
                    other_kinds.insert(word.to_owned());
                    continue;
                }
            }
            if !vars.get(word).is_some_and(|var| var.kind.is_some()) {
                order.push(word.to_owned());
            }
            let var = vars.entry(word.to_owned()).or_default();
            // Declarations carry no entity; two different entities are two
            // variables printed alike.
            match var.kind {
                None => var.kind = Some(token.kind),
                Some(kind) if kind != token.kind => var.mixed = true,
                Some(_) => {}
            }
            match (var.entity, token.entity) {
                (None, entity) => var.entity = entity,
                (Some(known), Some(entity)) if known != entity => var.mixed = true,
                _ => {}
            }
            var.tokens += 1;
            let declared = index > 0 && {
                let previous = span(index - 1);
                tokens[index - 1].kind == TokenKind::Type
                    && text[previous.end..range.start].trim().is_empty()
            };
            if written(text, range.start, range.end, declared) {
                var.defs += 1;
                if counter.as_deref() == Some(word) && header_range.contains(&range.start) {
                    var.header_defs += 1;
                }
            }
        }
        // Braces of the line, in order, outside literals and comments.
        let code = code_bytes(text);
        let last_open = code.iter().rposition(|&(_, b)| b == b'{');
        for (position, (_, byte)) in code.iter().enumerate() {
            match byte {
                b'{' => {
                    let counted = counter.is_some() && Some(position) == last_open;
                    if counted && let Some(name) = &counter {
                        let depth = braces.iter().filter(|&&counted| counted).count();
                        let var = vars.entry(name.clone()).or_default();
                        var.counter = Some(depth);
                        var.counter_loops += 1;
                    }
                    braces.push(counted);
                }
                b'}' => {
                    braces.pop();
                }
                _ => {}
            }
        }
    }
    // Every spelling of a nameable identifier in the code must be one of
    // its tokens, and no token of another kind may spell it.
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for line in lines {
        for range in identifiers(&line.text) {
            let word = &line.text[range];
            if let Some((name, _)) = vars.get_key_value(word) {
                *counts.entry(name.as_str()).or_default() += 1;
            }
        }
    }
    let counts: HashMap<String, usize> = counts
        .into_iter()
        .map(|(name, count)| (name.to_owned(), count))
        .collect();
    for (name, var) in &mut vars {
        if other_kinds.contains(name) || counts.get(name).copied().unwrap_or(0) != var.tokens {
            var.mixed = true;
        }
    }
    order.retain(|name| vars.get(name).is_some_and(|var| var.kind.is_some()));
    Evidence {
        vars,
        order,
        spelled,
    }
}

/// The code bytes of a line (outside literals and comments) with their
/// offsets.
fn code_bytes(text: &str) -> Vec<(usize, u8)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        match byte {
            b'"' | b'\'' => {
                at += 1;
                while at < bytes.len() && bytes[at] != byte {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => break,
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at = text[at + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |end| at + 2 + end + 2);
            }
            _ => {
                out.push((at, byte));
                at += 1;
            }
        }
    }
    out
}

/// Record the arguments and the result of the call whose callee token is
/// at `callee` and whose argument list closes at `close`.
fn call(
    text: &str,
    tokens: &[&crate::decompile::Token],
    callee: Range<usize>,
    close: usize,
    parts: &[Range<usize>],
    vars: &mut BTreeMap<String, Var>,
) {
    let name = &text[callee.clone()];
    let count = if parts.len() == 1 && text[parts[0].clone()].trim().is_empty() {
        0
    } else {
        parts.len()
    };
    let lone = |range: Range<usize>| -> Option<&crate::decompile::Token> {
        let mut found = tokens.iter().filter(|token| {
            let start = token.start as usize;
            start >= range.start && start + usize::from(token.len) <= range.end
        });
        let first = *found.next()?;
        (found.next().is_none()
            && first.start as usize == range.start
            && first.start as usize + usize::from(first.len) == range.end)
            .then_some(first)
    };
    for (index, part) in parts.iter().enumerate().take(count) {
        let (mut range, doubtful) = bare(text, part.clone());
        if doubtful {
            continue;
        }
        // One cast to a type: `(int32_t)v3`.
        if text[range.clone()].starts_with('(')
            && let Some((cast_end, _)) = group(text, range.start, b',')
            && lone(range.start + 1..cast_end).is_some_and(|token| token.kind == TokenKind::Type)
        {
            range = cast_end + 1..range.end;
        }
        let Some(token) = lone(range.clone()) else {
            continue;
        };
        let word = &text[range];
        if matches!(token.kind, TokenKind::Local | TokenKind::Param) && nameable(word, token.kind) {
            vars.entry(word.to_owned()).or_default().arguments.push((
                name.to_owned(),
                index,
                count,
            ));
        }
    }
    // `x = callee(...);` or `T x = callee(...);` as the whole statement.
    let after = &text[close + 1..];
    let (after, _) = bare(after, 0..after.len());
    if text[close + 1..][after].trim() != ";" {
        return;
    }
    let before = text[..callee.start].trim_end();
    let Some(before) = before.strip_suffix('=') else {
        return;
    };
    if before.ends_with(['=', '!', '<', '>', '+', '-', '*', '/', '%', '&', '|', '^']) {
        return;
    }
    let before = before.trim_end();
    let Some(target) = tokens.iter().find(|token| {
        token.start as usize + usize::from(token.len) == before.len()
            && matches!(token.kind, TokenKind::Local | TokenKind::Param)
    }) else {
        return;
    };
    let start = target.start as usize;
    let word = &text[start..before.len()];
    // Only blanks and a declared type stand before the variable.
    let lead = text[..start].trim();
    let indent = text.len() - text.trim_start().len();
    let typed = lead.is_empty()
        || tokens.iter().any(|token| {
            let end = token.start as usize + usize::from(token.len);
            token.kind == TokenKind::Type
                && token.start as usize == indent
                && end <= start
                && text[end..start].trim().is_empty()
        });
    if typed && nameable(word, target.kind) {
        vars.entry(word.to_owned())
            .or_default()
            .results
            .push(name.to_owned());
    }
}

/// The prototype of a callee as printed, when the function's library
/// types say that prototype typed `var`: a row of the prototype database
/// reached through an import, a library thunk or a symbol of the image
/// or a library signature's name (sources `built_in_table`, `symbol` and
/// `signature_match`), never a type inferred from a
/// callee's body.
fn prototype_for(
    family: Option<Family>,
    types: Option<&LibraryTypes>,
    var: &str,
    callee: &str,
) -> Option<protos::Prototype> {
    let family = family?;
    let types = types?;
    let found = protos::lookup(family, None, callee)?.prototype;
    let symbol = found.symbol();
    types
        .variables
        .iter()
        .any(|typed| {
            typed.name == var
                && matches!(
                    typed.source.as_str(),
                    "built_in_table" | "symbol" | "signature_match"
                )
                && typed.via.iter().any(|via| via == symbol)
        })
        .then_some(found)
}

/// Infer the names of a function's variables from its stored lines.
/// `excluded` says which stored identifiers keep their text (annotated);
/// `taken` which names the function's text or annotations already use.
pub fn infer(
    lines: &[SourceLine],
    family: Option<Family>,
    types: Option<&LibraryTypes>,
    excluded: &dyn Fn(&str) -> bool,
    taken: &dyn Fn(&str) -> bool,
) -> Vec<Inferred> {
    let evidence = gather(lines);
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for was in &evidence.order {
        let Some(var) = evidence.vars.get(was) else {
            continue;
        };
        if var.mixed || excluded(was) {
            continue;
        }
        let param = var.kind == Some(TokenKind::Param);
        let mut found: Option<(String, Source)> = None;
        // Arguments.
        if !param || var.defs == 0 {
            let mut names: BTreeMap<String, (String, usize, String, usize)> = BTreeMap::new();
            for (callee, index, count) in &var.arguments {
                let Some(prototype) = prototype_for(family, types, was, callee) else {
                    continue;
                };
                let fixed = prototype.param_count();
                if *count < fixed || (*count > fixed && !prototype.is_variadic()) {
                    continue;
                }
                let Some(declared) = prototype.params().nth(*index).and_then(|p| p.name) else {
                    continue;
                };
                if generic(declared) || !acceptable(declared) {
                    continue;
                }
                let entry = names.entry(declared.to_owned()).or_insert((
                    callee.clone(),
                    *index,
                    declared.to_owned(),
                    0,
                ));
                entry.3 += 1;
            }
            if names.len() == 1
                && let Some((name, (callee, index, declared, calls))) = names.into_iter().next()
            {
                found = Some((
                    name,
                    Source::Argument {
                        callee,
                        index,
                        declared,
                        calls,
                    },
                ));
            }
        }
        // A result.
        if found.is_none() && !param && var.defs == 1 && var.results.len() == 1 {
            let callee = &var.results[0];
            if let Some(prototype) = prototype_for(family, types, was, callee)
                && let Some(name) = result_name(prototype.symbol())
            {
                found = Some((
                    name.to_owned(),
                    Source::Result {
                        callee: callee.clone(),
                    },
                ));
            }
        }
        // A loop counter.
        if found.is_none()
            && !param
            && var.integer
            && var.counter_loops == 1
            && var.header_defs == 2
            && var.defs == 2
            && let Some(depth) = var.counter
            && let Some(name) = COUNTERS.get(depth)
        {
            found = Some(((*name).to_owned(), Source::LoopCounter { depth }));
        }
        let Some((base, source)) = found else {
            continue;
        };
        let mut name = base.clone();
        let mut suffix = 1;
        while used.contains(&name)
            || evidence.spelled.contains(&name)
            || evidence.vars.contains_key(&name)
            || taken(&name)
        {
            suffix += 1;
            name = format!("{base}_{suffix}");
            if suffix > 64 {
                break;
            }
        }
        if suffix > 64 {
            continue;
        }
        used.insert(name.clone());
        out.push(Inferred {
            was: was.clone(),
            name,
            source,
        });
    }
    out
}

/// Show `names` in the page `shown` of the stored lines `stored` (one
/// shown line per stored line). A stored identifier that another layer
/// rewrote on any line of the page (its code spells it a different number
/// of times than the stored line) keeps that layer's text. A line whose
/// value the types layer shows in the next one ([`READ_IN_PLACE`]) counts
/// with that one. Returns the new lines and the names applied.
pub fn rename_page<'n>(
    stored: &[SourceLine],
    shown: &[&str],
    names: &'n [Inferred],
) -> (Vec<String>, Vec<&'n Inferred>) {
    let applied: Vec<&Inferred> = names
        .iter()
        .filter(|inferred| {
            let mut moved = 0;
            stored.iter().zip(shown).all(|(line, shown)| {
                let expected = moved + occurrences(&line.text, &inferred.was);
                moved = 0;
                if shown.trim() == READ_IN_PLACE {
                    moved = expected;
                    return true;
                }
                expected == occurrences(shown, &inferred.was)
            }) && moved == 0
        })
        .collect();
    let by_was: HashMap<&str, &str> = applied
        .iter()
        .map(|inferred| (inferred.was.as_str(), inferred.name.as_str()))
        .collect();
    let texts = shown
        .iter()
        .map(|text| {
            let mut out = String::with_capacity(text.len() + 16);
            let mut last = 0;
            for range in identifiers(text) {
                if let Some(name) = by_was.get(&text[range.clone()]) {
                    out.push_str(&text[last..range.start]);
                    out.push_str(name);
                    last = range.end;
                }
            }
            out.push_str(&text[last..]);
            out
        })
        .collect();
    (texts, applied)
}

/// The `names` object of an answer: the names shown.
pub fn summary(applied: &[&Inferred]) -> Value {
    let rows: Vec<Value> = applied
        .iter()
        .take(MAX_LISTED)
        .map(|inferred| inferred.row())
        .collect();
    json!({
        "basis": "inferred",
        "count": applied.len(),
        "inferred": rows,
        "note": NOTE,
    })
}

#[cfg(test)]
#[path = "inferred_names_tests.rs"]
mod tests;
