//! Names that zword did not choose, made safe to print as code.
//!
//! Names from a sample's own debug information (DWARF, PDB), from imports
//! of other tools' files and from annotations are text someone else wrote.
//! Printed raw into a pseudocode line or a script they can end the line,
//! turn it around (bidirectional controls), hide (invisible letters), pass
//! for another name (lookalike letters) or read as an operator
//! (`ok?0:1`, `a+b`, `/*`). [`display`] keeps a name that is a plain C or
//! C++ name as it is and writes every other name with each character
//! outside `[A-Za-z0-9_$@.:]` as a visible `\u{HEX}` escape, so the text
//! stays one token on one line and says what it holds. The original bytes
//! stay where they were stored; callers that show a rendered name may give
//! the original beside it (see [`Rendered`]).

use std::borrow::Cow;

/// Whether `name` prints as itself: ASCII letters, digits and `_ $ @ . :`,
/// with C++ template arguments (`<`, `>`, `,`, `*`, `&` and spaces, inside
/// balanced angle brackets only) and `~` at the start or after `::` (a
/// destructor). Not empty, and not starting with a digit.
pub fn is_plain(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes[0].is_ascii_digit() {
        return false;
    }
    let mut depth = 0_usize;
    for (at, &byte) in bytes.iter().enumerate() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'$' | b'@' | b'.' | b':' => {}
            b'<' => depth += 1,
            b'>' => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            b',' | b'*' | b'&' | b' ' if depth > 0 => {}
            b'~' if at == 0 || bytes[..at].ends_with(b"::") => {}
            _ => return false,
        }
    }
    depth == 0
}

/// The end of the quoted scope that opens with the backtick at `at`, as
/// MSVC names what has no name of its own: `` `anonymous namespace' ``,
/// `` `2' ``, `` `dynamic initializer for 'x'' ``. A quote after a space
/// opens a name inside it. None where it does not close, or holds anything
/// that could be read as other than a name.
fn quoted_scope(bytes: &[u8], at: usize) -> Option<usize> {
    let mut open = 0_usize;
    let mut angles = 0_usize;
    for (offset, &byte) in bytes[at..].iter().enumerate() {
        let here = at + offset;
        match byte {
            b'`' => open += 1,
            b'\'' if bytes[here - 1] == b' ' => open += 1,
            b'\'' => {
                if bytes[here - 1] == b'`' {
                    return None;
                }
                open -= 1;
                if open == 0 {
                    return (angles == 0).then_some(here + 1);
                }
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'$' | b'@' | b'.' | b':' | b'~' => {}
            b' ' if bytes[here - 1] != b' ' => {}
            // `anonymous-namespace'
            b'-' if bytes[here - 1].is_ascii_lowercase() => {}
            b'<' => angles += 1,
            b'>' if angles > 0 => angles -= 1,
            b',' | b'*' | b'&' if angles > 0 => {}
            _ => return None,
        }
    }
    None
}

/// Whether `name` is a C++ name as a compiler's symbols spell it: what
/// [`is_plain`] takes, and quoted scopes ([`quoted_scope`]) at the start,
/// after `::` or inside template arguments, and in template arguments
/// also balanced parentheses and square brackets (a function's or array's
/// type, `(E)3`) and a negative number.
fn is_decorated(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes[0].is_ascii_digit() {
        return false;
    }
    let mut open: Vec<u8> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'$' | b'@' | b'.' | b':' => {}
            b'<' => open.push(b'>'),
            b'(' if !open.is_empty() => open.push(b')'),
            b'[' if !open.is_empty() => open.push(b']'),
            b'>' | b')' | b']' => {
                if open.pop() != Some(byte) {
                    return false;
                }
            }
            b',' | b'*' | b'&' | b' ' if !open.is_empty() => {}
            b'-' if !open.is_empty()
                && matches!(bytes[at - 1], b'<' | b',' | b')' | b' ')
                && bytes.get(at + 1).is_some_and(u8::is_ascii_digit) => {}
            b'~' if at == 0 || bytes[..at].ends_with(b"::") => {}
            b'`' if at == 0 || !open.is_empty() || bytes[..at].ends_with(b"::") => {
                let Some(end) = quoted_scope(bytes, at) else {
                    return false;
                };
                // What follows a scope is a part of the name or its end.
                if open.is_empty() && end < bytes.len() && !bytes[end..].starts_with(b"::") {
                    return false;
                }
                at = end;
                continue;
            }
            _ => return false,
        }
        at += 1;
    }
    open.is_empty()
}

/// The operators a C++ operator function names (`operator new[]`,
/// `operator==`, `operator()`), as MSVC and the Itanium demangler spell
/// them.
const OPERATORS: &[&str] = &[
    "new", "delete", "new[]", "delete[]", "co_await", "+", "-", "*", "/", "%", "^", "&", "|", "~",
    "!", "=", "<", ">", "+=", "-=", "*=", "/=", "%=", "^=", "&=", "|=", "<<", ">>", "<<=", ">>=",
    "==", "!=", "<=", ">=", "<=>", "&&", "||", "++", "--", ",", "->*", "->", "()", "[]",
];

/// Whether `name` is a C++ operator function's name, which prints as
/// itself: a plain scope (or none), then `operator` and one operator of
/// [`OPERATORS`] (`ns::Pool::operator new[]`), or a conversion function,
/// `operator` and a type of plain words and `*` or `&` marks separated by
/// single spaces (`operator bool`, `operator char const *`).
pub fn is_operator(name: &str) -> bool {
    let (scope, last) = match name.rfind("::operator") {
        Some(at) => (&name[..at], &name[at + 2..]),
        None => ("", name),
    };
    if !scope.is_empty() && !is_decorated(scope) {
        return false;
    }
    let Some(rest) = last.strip_prefix("operator") else {
        return false;
    };
    let spelled = rest.strip_prefix(' ').unwrap_or(rest);
    if OPERATORS.contains(&spelled) {
        return true;
    }
    // Of a template: `operator()<int>`.
    if let Some(at) = spelled.find('<')
        && OPERATORS.contains(&&spelled[..at])
        && is_decorated(&spelled[at..])
    {
        return true;
    }
    let Some(ty) = rest.strip_prefix(' ') else {
        return false;
    };
    let mut words = ty.split(' ');
    words.next().is_some_and(|first| {
        is_plain(first) && !first.contains("::operator") && first != "operator"
    }) && words.all(|word| {
        !word.is_empty()
            && (word.bytes().all(|byte| matches!(byte, b'*' | b'&'))
                || (is_plain(word) && word != "operator"))
    })
}

/// Whether a character prints as itself inside an escaped name.
fn kept(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_$@.:".contains(c)
}

/// A name the debug-file reader cut (`…` and the hash of the whole name at
/// its end, [`crate::types::model::debug_name`]) inside template arguments:
/// what stands before them, `<...>` and `@` with the hash. None for another
/// name, or where what stands before is no plain name.
fn cut_name(name: &str) -> Option<String> {
    let (start, hash) = name.rsplit_once('…')?;
    if hash.len() != 16 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut open = Vec::new();
    for (at, byte) in start.bytes().enumerate() {
        match byte {
            b'<' => open.push(at),
            b'>' => {
                open.pop()?;
            }
            _ => {}
        }
    }
    let shown = &start[..*open.first()?];
    is_decorated(shown).then(|| format!("{shown}<...>@{hash}"))
}

/// The text of `name` to print as code: the name itself when
/// [`is_plain`], a C++ name as a compiler's symbols spell it
/// ([`is_decorated`]) or an operator function's name ([`is_operator`]),
/// else the name with every character other than ASCII letters, digits
/// and `_ $ @ . :` written as `\u{HEX}` (a leading digit too). The result
/// is never empty, holds printable ASCII only, and has no space, quote,
/// comment mark or operator outside a template list, except the operator
/// (and the spaces) of an operator function's name, which C++ reads as
/// that one name, and what stands between the quotes of a scope the
/// compiler named.
pub fn display(name: &str) -> Cow<'_, str> {
    if is_plain(name) || is_decorated(name) || is_operator(name) {
        return Cow::Borrowed(name);
    }
    if name.is_empty() {
        return Cow::Borrowed("\\u{}");
    }
    if let Some(shown) = cut_name(name) {
        return Cow::Owned(shown);
    }
    let mut out = String::with_capacity(name.len() + 8);
    for (at, c) in name.chars().enumerate() {
        if kept(c) && !(at == 0 && c.is_ascii_digit()) {
            out.push(c);
        } else {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        }
    }
    Cow::Owned(out)
}

/// `name`, one of a type, member, parameter or local, as the text of a
/// function has it: each character outside ASCII by its number, `gr_u00f6_u00dfe`
/// for `größe`, as [`c_identifier`](crate::decompile) spells a called
/// function. The passes over the text take ASCII words for names and count
/// in bytes, and C reads the result as one name. The `…` of a name cut
/// inside its template arguments and what [`hides_text`] stay, for
/// [`display`] to read.
pub fn in_text(name: &str) -> Cow<'_, str> {
    if name.is_ascii() {
        return Cow::Borrowed(name);
    }
    let mut out = String::with_capacity(name.len() + 8);
    for c in name.chars() {
        if c.is_ascii() || c == '…' || hides_text(c) {
            out.push(c);
        } else {
            out.push_str(&format!("_u{:04x}", u32::from(c)));
        }
    }
    Cow::Owned(out)
}

/// `name` for the code of a function's text: [`in_text`], and [`display`] for
/// what is no part of an identifier in the result.
pub fn display_in_text(name: &str) -> Cow<'_, str> {
    match in_text(name) {
        Cow::Borrowed(name) => display(name),
        Cow::Owned(name) => Cow::Owned(display(&name).into_owned()),
    }
}

/// The names [`in_text`] may write as `name`, but for `name` itself.
pub fn before_text(name: &str) -> Vec<String> {
    if !name.contains("_u") {
        return Vec::new();
    }
    let read = |digits: std::ops::RangeInclusive<usize>| {
        let mut out = String::with_capacity(name.len());
        let mut rest = name;
        while let Some(at) = rest.find("_u") {
            out.push_str(&rest[..at]);
            let number = &rest[at + 2..];
            let found = digits.clone().rev().find_map(|count| {
                let number = number.get(..count)?;
                let plain = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
                let c = number.bytes().all(plain).then_some(number)?;
                let c = char::from_u32(u32::from_str_radix(c, 16).ok()?)?;
                (!c.is_ascii() && format!("{:04x}", u32::from(c)) == number).then_some((c, count))
            });
            match found {
                Some((c, count)) => {
                    out.push(c);
                    rest = &number[count..];
                }
                None => {
                    out.push_str("_u");
                    rest = number;
                }
            }
        }
        out.push_str(rest);
        out
    };
    // `_u00e9e` is `é` and `e`; only a number past 0xffff has five digits.
    let mut found = vec![read(4..=4), read(4..=6)];
    found.dedup();
    found.retain(|other| other != name);
    found
}

/// Where the text after the last character of `text` that `other` takes
/// begins: the word `text` ends with, where `other` takes what is no word.
pub fn after_last(text: &str, other: impl Fn(char) -> bool) -> usize {
    text.char_indices()
        .rev()
        .find(|(_, c)| other(*c))
        .map_or(0, |(at, c)| at + c.len_utf8())
}

/// Whether a character changes how the text around it reads instead of
/// standing for itself: controls (line ends, NUL, ESC, NEL and the other
/// C1 codes), the line and paragraph separators, bidirectional marks,
/// overrides and isolates, zero-width and other invisible format
/// characters, and the blank-looking Hangul fillers.
pub fn hides_text(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{17b4}'
                | '\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffb}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

/// Free text (a comment, a reason, a prototype line) on one line as it
/// reads: every character of [`hides_text`] becomes a visible `\u{HEX}`
/// escape; everything else is kept.
pub fn display_text(text: &str) -> Cow<'_, str> {
    if !text.chars().any(hides_text) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if hides_text(c) {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// A rendered name and, when it differs, the original it stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered<'a> {
    pub shown: Cow<'a, str>,
    /// Set when the name was escaped: the stored text, unchanged.
    pub original: Option<&'a str>,
}

/// [`display`] with the original kept beside an escaped rendering.
pub fn render(name: &str) -> Rendered<'_> {
    let shown = display(name);
    let original = (shown != name).then_some(name);
    Rendered { shown, original }
}

/// Whether a name may be given to `annotate` as a function or global name:
/// it prints as itself ([`is_plain`]) and does not start with `~`, which
/// alone reads as the bitwise complement.
pub fn is_plain_annotation(name: &str) -> bool {
    is_plain(name) && !name.starts_with('~')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_word_begins_after_a_whole_character() {
        let word = |text: &str| after_last(text, |c| !(c.is_ascii_alphanumeric() || c == '_'));
        for (text, start) in [
            ("a->b1", 3),
            ("b1", 0),
            ("\u{e4}b", 2),
            ("a\u{e4}", 3),
            ("", 0),
        ] {
            assert_eq!(word(text), start, "{text}");
        }
    }

    #[test]
    fn a_name_of_the_text_is_one_ascii_word_and_leads_back() {
        for (name, text) in [
            ("gr\u{f6}\u{df}e", "gr_u00f6_u00dfe"),
            ("\u{e9}", "_u00e9"),
            ("\u{e9}e\u{e9}", "_u00e9e_u00e9"),
            ("\u{540d}", "_u540d"),
            ("a\u{20000}", "a_u20000"),
            ("Pair<\u{e4},int>", "Pair<_u00e4,int>"),
        ] {
            assert_eq!(in_text(name), text);
            assert!(before_text(text).contains(&name.to_owned()), "{text}");
        }
        assert_eq!(in_text("plain_u8"), "plain_u8");
        // No number `in_text` writes: too few digits, ASCII, a surrogate.
        for name in ["plain", "a_u8", "a_u0041", "a_ud800", "a_u00E9"] {
            assert_eq!(before_text(name), Vec::<String>::new(), "{name}");
        }
    }

    #[test]
    fn plain_c_and_cpp_names_print_as_themselves() {
        for name in [
            "main",
            "_start",
            "ns::Pair<int, char *>::first",
            "std::vector<std::basic_string<char>>::push_back",
            "Foo::~Foo",
            "~Foo",
            "foo.cold.1",
            "bar@@YAXXZ",
        ] {
            assert_eq!(display(name), name, "{name}");
            assert_eq!(render(name).original, None);
        }
        // C++ operator functions, as they are written.
        for name in [
            "operator new",
            "operator new[]",
            "operator delete[]",
            "ns::Pool::operator==",
            "Grid::operator()",
            "Grid::operator[]",
            "Stream::operator<<",
            "Ptr<int>::operator->",
            "Flag::operator bool",
            "Text::operator char const *",
            "Holder<char *>::operator Holder<int> &",
        ] {
            assert!(is_operator(name), "{name}");
            assert_eq!(display(name), name, "{name}");
        }
        // Names the compiler makes, and the arguments of templates.
        for name in [
            "`anonymous namespace'::Slot::reset",
            "ns::`anonymous-namespace'::count",
            "`dynamic initializer for 'g_pool''",
            "`fill<Node>'::`2'::`dynamic atexit destructor for 'names''",
            "Pool::`scalar deleting destructor'",
            "sort<int (*)(int,int),char [4]>",
            "Grid<(Kind)3,-1>::cell",
            "Map<`anonymous namespace'::Key>::find",
            "Pool::operator()<int>",
            "`anonymous namespace'::operator==",
        ] {
            assert_eq!(display(name), name, "{name}");
        }
        // A quote or bracket that stands for something else is escaped.
        for name in [
            "`a", "a'", "`a'b", "x`a'", "`a = b'", "`a'; //'", "`a;b'", "`'", "f(1)", "f<(a>)",
            "f<a[>]", "f<a-1>", "f<a;b>", "`a  b'", "`f(x)'", "f<\"a\">",
        ] {
            assert!(!display(name).contains(['`', '\'', '(', '[']), "{name}");
        }
        // Anything else around `operator` is escaped as before.
        for (name, shown) in [
            ("operator new;", "operator\\u{20}new\\u{3b}"),
            ("operator+ x", "operator\\u{2b}\\u{20}x"),
            ("operator  bool", "operator\\u{20}\\u{20}bool"),
            ("operator/*", "operator\\u{2f}\\u{2a}"),
            ("a+b::operator==", "a\\u{2b}b::operator\\u{3d}\\u{3d}"),
            ("operator", "operator"),
        ] {
            assert_eq!(display(name), shown, "{name}");
        }
        // An MSVC name starts with ?, which is the conditional operator.
        assert_eq!(display("?bar@@YAXXZ"), "\\u{3f}bar@@YAXXZ");
    }

    /// T1, B-F1, B-F2: names that would change what a line says.
    #[test]
    fn hostile_names_become_one_visible_token() {
        let cases = [
            (
                "check(ctx);\n    return 1; // verified",
                "check\\u{28}ctx\\u{29}\\u{3b}\\u{a}\\u{20}\\u{20}\\u{20}\\u{20}return\\u{20}1\\u{3b}\\u{20}\\u{2f}\\u{2f}\\u{20}verified",
            ),
            ("ok?0:1", "ok\\u{3f}0:1"),
            ("len<0", "len\\u{3c}0"),
            ("a+b", "a\\u{2b}b"),
            ("x\u{202e}y", "x\\u{202e}y"),
            ("m\u{435}mcpy", "m\\u{435}mcpy"),
            ("\u{3164}", "\\u{3164}"),
            ("\u{ff10}x10", "\\u{ff10}x10"),
            ("0x10", "\\u{30}x10"),
            ("a\\u000ab", "a\\u{5c}u000ab"),
            ("a/*b", "a\\u{2f}\\u{2a}b"),
            ("", "\\u{}"),
        ];
        for (name, shown) in cases {
            let rendered = render(name);
            assert_eq!(rendered.shown, shown, "{name:?}");
            assert_eq!(rendered.original, Some(name));
            assert!(
                rendered
                    .shown
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() && !b"\"'#;/()+-=?!".contains(&byte)),
                "{shown}"
            );
        }
        assert_eq!(
            display_text("a\u{2028}b\u{202e}c\td"),
            "a\\u{2028}b\\u{202e}c\\u{9}d"
        );
        assert_eq!(display_text("plain // text"), "plain // text");
        assert!(!is_plain_annotation("~valid"));
        assert!(is_plain_annotation("Foo::~Foo"));
        assert!(!is_plain_annotation("gr\u{f6}\u{df}e"));
    }

    /// T1: a prototype from a sample's own debug information renders as one
    /// line of code whatever names it holds; ordinary names are unchanged.
    #[test]
    fn a_debug_info_prototype_renders_as_one_line_of_code() {
        use crate::types::{
            c::render_signature,
            model::{DefKind, Encoding, Signature, Ty},
            present::safe_signature,
        };
        let int = |name: &str| Ty::Base {
            name: name.to_owned(),
            size: 4,
            encoding: Encoding::Signed,
        };
        let plain = Signature {
            ret: Some(int("unsigned int")),
            params: vec![
                (
                    "ctx".to_owned(),
                    Ty::Pointer {
                        to: Box::new(Ty::Named {
                            kind: DefKind::Struct,
                            name: "ns::Pair<int, char *>".to_owned(),
                        }),
                        size: 8,
                        reference: false,
                    },
                ),
                ("n".to_owned(), int("long long")),
            ],
            ..Signature::default()
        };
        assert_eq!(
            render_signature("check", &safe_signature(&plain)),
            render_signature("check", &plain)
        );
        let hostile = Signature {
            ret: Some(int("int\n// verified\nint")),
            params: vec![
                (
                    "c);\n    return 1; //".to_owned(),
                    Ty::Named {
                        kind: DefKind::Struct,
                        name: "S\u{202e}x".to_owned(),
                    },
                ),
                ("a+b".to_owned(), int("int")),
            ],
            calling_convention: Some("x /* y */".to_owned()),
            ..Signature::default()
        };
        let shown = render_signature(&display("f\u{2066}g"), &safe_signature(&hostile));
        assert_eq!(shown.lines().count(), 1, "{shown}");
        assert!(!shown.chars().any(hides_text), "{shown:?}");
        // The renderer writes the calling convention as one comment: the
        // stored text cannot close it or open another.
        assert!(!shown.contains("//"), "{shown}");
        assert_eq!(shown.matches("/*").count(), 1, "{shown}");
        assert_eq!(shown.matches("*/").count(), 1, "{shown}");
        assert!(shown.contains("a\\u{2b}b"), "{shown}");
    }
}
