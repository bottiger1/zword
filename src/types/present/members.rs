//! Calls through members, variables and globals that are pointers to
//! functions.
//!
//! `(**(uint64_t*)(*v5 + 8))(v5, 3)` calls what the second member of the
//! structure `*v5` points to. Where the types say that this member points to
//! a function, the call reads `v5->ops->move(v5, 3)`, and the member's
//! prototype says of the arguments and the result what that of a direct call
//! does. The code is not asked for it: what it shows otherwise stays in the
//! text, with a note.
//!
//! `(*rcx)(rdx, 3)` calls what the parameter in RCX points to: `visit(item,
//! 3)` where the prototype has it as `int (*visit)(struct item *, int)`. The
//! same holds of a variable that is found to have such a type and of a
//! global.

use super::{
    Context, LineEdit, integer_class, is_identifier, listed_arguments, operand, own, virtuals,
};
use crate::annotations::inferred_names::group;
use crate::decompile::SourceLine;
use crate::decompile::guesses;
use crate::decompile::tokens::{EntityRef, TokenKind};
use crate::types::flow::{self, Read, ResultUse};
use crate::types::model::{DefKind, Encoding, Signature, Ty};

/// The value of a call through a member whose prototype returns nothing.
const VOID_MEMBER: &str = "a value is taken from a call through a member whose prototype \
     returns none";

/// How a call names the XMM register that may be an argument instead of the
/// integer register it shows: `/*?*/ v1 /* or xmm1=v2 */`.
pub(super) const OTHER_REGISTER: &str = " /* or xmm";

/// What a call through a member whose prototype returns a `float` or
/// `double` leaves in RAX.
const FLOAT_MEMBER: &str = "an integer is taken from a call through a member whose \
     prototype returns a float";

/// The same where the text takes a value and the code may not: a register
/// left as it was is a part of what the text computes.
const MAYBE_VOID_MEMBER: &str = "whether a value is taken from a call through a member whose \
     prototype returns none could not be checked";
const MAYBE_FLOAT_MEMBER: &str = "whether an integer is taken from a call through a member whose \
     prototype returns a float could not be checked";

/// What is said where neither the code nor the text tells whether a call
/// passes what the prototype takes.
pub(crate) const UNCHECKED: &str = "the arguments shown could not be checked against the prototype";

/// The same of a call through a variable or a global.
const VOID_POINTER: &str = "a value is taken from a call through a pointer whose prototype \
     returns none";
const FLOAT_POINTER: &str = "an integer is taken from a call through a pointer whose \
     prototype returns a float";
const MAYBE_VOID_POINTER: &str = "whether a value is taken from a call through a pointer whose \
     prototype returns none could not be checked";
const MAYBE_FLOAT_POINTER: &str = "whether an integer is taken from a call through a pointer \
     whose prototype returns a float could not be checked";

/// A call through a member, a variable or a global that points to a
/// function.
#[derive(Debug, Clone)]
pub(super) struct MemberCall {
    /// The callee in the text, with its parentheses.
    pub start: usize,
    pub end: usize,
    /// How the callee reads; None where it stays, a variable that holds the
    /// member's value.
    shown: Option<String>,
    /// The name of the member, the variable or the global.
    name: String,
    /// A member by the bytes from the start of the table to it.
    callee: flow::Called,
    pub signature: Signature,
    /// The call instructions, where the line says which.
    sites: Vec<u64>,
}

/// A chain of members loaded, the last a pointer to a function.
struct Chain {
    shown: String,
    name: String,
    offset: i64,
    signature: Signature,
}

/// The call or jump through a pointer that `line` shows; none where it shows
/// more than one, as nothing says which is which.
pub(super) fn sites(line: &SourceLine) -> Vec<u64> {
    let mut sites = line.call_sites.iter().filter(|site| site.indirect);
    match (sites.next(), sites.next()) {
        (Some(site), None) => vec![site.source.address],
        _ => Vec::new(),
    }
}

/// The direct calls `line` shows; for no call, every one of its function.
fn direct(line: &SourceLine) -> Vec<u64> {
    (line.call_sites.iter())
        .filter(|site| !site.indirect)
        .map(|site| site.source.address)
        .collect()
}

/// The bytes a cast to the integer type `spelled` keeps.
fn integer_bytes(spelled: &str) -> Option<u64> {
    let digits = spelled
        .trim_start_matches('u')
        .strip_prefix("int")?
        .strip_suffix("_t")?;
    digits.parse::<u64>().ok().map(|bits| bits / 8)
}

/// `start..end` of `code` with the parentheses that hold nothing else.
fn wrapped(code: &str, mut start: usize, mut end: usize) -> (usize, usize) {
    while let Some(before) = code[..start].strip_suffix('(')
        && (before.is_empty() || before.ends_with([' ', '(']))
        && code[end..].trim_start().starts_with(')')
    {
        // `((*f)(x)   )`: a comment stood there.
        end += code[end..].len() - code[end..].trim_start().len() + 1;
        start -= 1;
    }
    (start, end)
}

/// What the text before a call makes of its result.
enum Taken<'t> {
    /// A statement of its own.
    Nothing,
    /// The whole value of `return`.
    Returned,
    /// The whole value of the variable.
    Assigned(&'t str),
    /// A value stored in memory, whose size the text does not say here.
    Stored,
    /// So many bytes of RAX.
    Bytes(u64),
}

/// `& 0xff`: the bytes of a value that a mask after it keeps.
fn masked(after: &str) -> Option<u64> {
    let rest = after.trim_start().strip_prefix("& 0x")?;
    let end = rest
        .find(|c: char| !c.is_ascii_hexdigit())
        .unwrap_or(rest.len());
    let mask = u64::from_str_radix(&rest[..end], 16).ok()?;
    Some(u64::from(64 - mask.leading_zeros()).div_ceil(8))
}

fn taken(before: &str) -> Taken<'_> {
    let before = before.trim_end();
    if before.is_empty() || before.ends_with([';', '{', '}']) || before.ends_with("else") {
        return Taken::Nothing;
    }
    if before.ends_with("return") {
        return Taken::Returned;
    }
    if let Some(place) = before.strip_suffix(" =") {
        let name = place.rsplit([' ', '*']).next().unwrap_or(place);
        if is_identifier(name) && !place.trim_start().starts_with('*') {
            return Taken::Assigned(name);
        }
        return Taken::Stored;
    }
    // A pointer made of it is as wide as what it is given to.
    if before.ends_with("*)")
        && let Some((outer, _)) = before.rsplit_once('(')
        && outer.ends_with("= ")
    {
        return taken(outer);
    }
    // `if (x) f();`: the condition's parenthesis.
    if let Some(inside) = before.strip_suffix(')') {
        if let Some((_, cast)) = inside.rsplit_once('(')
            && let Some(bytes) = integer_bytes(cast)
        {
            return Taken::Bytes(bytes);
        }
        if before.trim_start().starts_with("if (") || before.trim_start().starts_with("while (") {
            return Taken::Nothing;
        }
    }
    Taken::Bytes(8)
}

/// Whether `value` only reads: it can be left out, or stand in a note.
fn read_only(value: &str) -> bool {
    let value = ["__float_bits(", "__double_bits("]
        .iter()
        .fold(value.to_owned(), |value, bits| value.replace(bits, "("));
    let global = value
        .strip_prefix("g_")
        .is_some_and(|address| address.bytes().all(|byte| byte.is_ascii_alphanumeric()));
    global || super::pure_argument(&value)
}

/// What `edits` make of `from..to` of `text`; None where one of them is only
/// partly in it.
pub(super) fn edited(text: &str, (from, to): (usize, usize), edits: &[LineEdit]) -> Option<String> {
    let mut out = String::new();
    let mut at = from;
    // What is inserted at either end belongs to it.
    let inside = |edit: &&LineEdit| match edit.start == edit.end {
        true => from <= edit.start && edit.end <= to,
        false => edit.start < to && from < edit.end,
    };
    for edit in edits.iter().filter(inside) {
        out.push_str(text.get(at..edit.start)?);
        out.push_str(&edit.text);
        at = edit.end;
    }
    out.push_str(text.get(at..to)?);
    Some(out)
}

/// The kind of the note of [`guesses::shows_fewer`] behind a list that has been
/// filled since ([`Context::handed_arguments`]).
pub(super) const FILLED: &str = "filled";

/// Whether `edit` notes behind the list that ends at `close` that it was not
/// checked, or how many arguments it shows.
pub(super) fn says_fewer(edit: &LineEdit, close: usize) -> bool {
    edit.start == close + 1
        && (edit.text == format!(" /* {UNCHECKED} */") || edit.text.contains("; the call shows "))
}

impl Context<'_> {
    /// The prototype of the function a pointer of type `ty` is of. An
    /// element without a name of its own (`name` is `[2]`) whose prototype
    /// lists nothing says nothing: g++ gives its tables of virtual functions
    /// that type.
    pub(super) fn function_pointed(&self, ty: &Ty, name: &str) -> Option<Signature> {
        if name.contains("_vptr") || name.contains(virtuals::TABLE) {
            return None;
        }
        let Ty::Pointer { to, .. } = self.strip(ty) else {
            return None;
        };
        let Ty::Function(signature) = self.strip(&to) else {
            return None;
        };
        (!(name.ends_with(']') && signature.params.is_empty())).then_some(*signature)
    }

    /// The members loaded through `name` at `offsets`, each a pointer in what
    /// the one before points to, where the last points to a function.
    fn member_chain(&mut self, name: &str, offsets: &[i64]) -> Option<Chain> {
        let ty = self.vars.get(name)?.ty.clone();
        let shown = self.typed_base(name, Some(&ty));
        self.chain_from(shown, ty, offsets)
    }

    /// The same through what reads `shown` and is of type `ty`.
    fn chain_from(&mut self, mut shown: String, mut ty: Ty, offsets: &[i64]) -> Option<Chain> {
        let bytes = u64::from(self.abi.pointer_size);
        let mut last = String::new();
        for &offset in offsets {
            let Ty::Pointer {
                to,
                reference: false,
                ..
            } = self.strip(&ty)
            else {
                return None;
            };
            let (member, path) = self.member_type(&to, offset, bytes)?;
            // What follows an object the pointer is to, where its members end
            // before the one read, is no element known of.
            let past = path.starts_with('[') && self.aggregate(&to).is_some();
            if past || self.one_of_several(&to, u64::try_from(offset).ok()?, 0) {
                return None;
            }
            if path.contains(virtuals::TABLE) || path.contains("_vptr") {
                return None;
            }
            let arrow = if path.starts_with('[') { "" } else { "->" };
            shown = format!("{shown}{arrow}{path}");
            last = path;
            ty = member;
        }
        let signature = self.function_pointed(&ty, &last)?;
        Some(Chain {
            shown,
            name: last,
            offset: *offsets.last()?,
            signature,
        })
    }

    /// Whether a call of the type `signature` can be shown with its arguments
    /// in order: Microsoft x64 lists every argument by its position, System V
    /// the integers first. Where a parameter is on the stack beside a number,
    /// or is an object, the text does not tell which argument is which.
    pub(super) fn in_text_order(&self, signature: &Signature) -> bool {
        if self.abi.name != "sysv-x86_64" {
            return true;
        }
        let plain =
            |ty: &Ty| self.scalar(ty).is_some() || integer_class(ty, &self.abi, &self.resolvers, 0);
        signature.params.iter().all(|(_, ty)| plain(ty)) && !self.number_beside_stack(signature)
    }

    /// Whether a System V call of the type `signature` passes a number and
    /// also something on the stack, which the text lists before it.
    fn number_beside_stack(&self, signature: &Signature) -> bool {
        let number = |(_, ty): &(String, Ty)| self.scalar(ty).is_some();
        self.abi.name == "sysv-x86_64"
            && signature.params.iter().any(number)
            && (self.parameter_registers(signature).iter())
                .any(|(place, _)| place.starts_with("stack_"))
    }

    /// Whether a System V call of the type `signature` passes an object so
    /// that the text does not list one argument for each parameter in order:
    /// in two registers, on the stack, or in an XMM register before an
    /// integer. Not where the registers of an object are not known here: the
    /// line then says that the arguments could not be checked.
    fn object_apart(&self, signature: &Signature) -> bool {
        if self.abi.name != "sysv-x86_64" {
            return false;
        }
        let mut objects = (signature.params.iter().enumerate())
            .filter(|(_, (_, ty))| {
                self.scalar(ty).is_none() && !integer_class(ty, &self.abi, &self.resolvers, 0)
            })
            .map(|(index, _)| index)
            .peekable();
        if objects.peek().is_none() {
            return false;
        }
        let Some((taken, _)) = self.parameters_taken(signature) else {
            return false;
        };
        let number = |entry: &(usize, String, Option<u8>)| entry.1.starts_with("xmm");
        objects.any(|object| taken.iter().filter(|entry| entry.0 == object).count() != 1)
            || taken
                .windows(2)
                .any(|pair| number(&pair[0]) && !number(&pair[1]))
    }

    /// Whether what `ty` is has pointers of several types at `offset`, one to
    /// a function.
    pub(super) fn several_pointers(&self, ty: &Ty, offset: u64) -> bool {
        let mut there = Vec::new();
        self.pointers_at(ty, offset, 0, &mut there);
        let function = |ty: &Ty| self.function_there(ty, 0, 0);
        there.iter().any(function) && there.iter().any(|ty| *ty != there[0])
    }

    /// The pointers at `offset` of what `ty` is, one of each member there.
    fn pointers_at(&self, ty: &Ty, offset: u64, depth: usize, out: &mut Vec<Ty>) {
        if depth > 16 {
            return;
        }
        let ty = self.strip(ty);
        let within = |ty: &Ty, offset: u64| match self.size_of(ty) {
            Some(size) if size > 0 => offset % size,
            _ => offset,
        };
        match &ty {
            Ty::Pointer { .. } if within(&ty, offset) == 0 => out.push(ty),
            Ty::Array { of, .. } => self.pointers_at(of, within(of, offset), depth + 1, out),
            _ => {
                let offset = within(&ty, offset);
                let Some(def) = self.aggregate(&ty) else {
                    return;
                };
                for field in &def.fields {
                    let size = self.size_of(&field.ty).unwrap_or(0);
                    if field.offset <= offset && offset < field.offset + size {
                        self.pointers_at(&field.ty, offset - field.offset, depth + 1, out);
                    }
                }
            }
        }
    }

    /// Whether a union has more than one pointer to a function at `offset` of
    /// what `ty` is: which member a call goes through is not in the code.
    fn one_of_several(&self, ty: &Ty, offset: u64, depth: usize) -> bool {
        let mut ty = self.strip(ty);
        let mut offset = offset;
        if let Some(size) = self.size_of(&ty).filter(|size| *size > 0) {
            offset %= size;
        }
        while let Ty::Array { of, .. } = &ty {
            let Some(size) = self.size_of(of).filter(|size| *size > 0) else {
                return false;
            };
            offset %= size;
            ty = self.strip(of);
        }
        let Some(def) = self.aggregate(&ty).filter(|_| depth < 16) else {
            return false;
        };
        let there: Vec<_> = def
            .fields
            .iter()
            .filter(|field| {
                field.offset <= offset
                    && self
                        .size_of(&field.ty)
                        .is_some_and(|size| offset < field.offset + size)
            })
            .collect();
        there
            .iter()
            .filter(|field| self.function_there(&field.ty, offset - field.offset, depth + 1))
            .count()
            > 1
            || there
                .iter()
                .any(|field| self.one_of_several(&field.ty, offset - field.offset, depth + 1))
    }

    /// Whether what `ty` is has a pointer to a function at `offset`.
    fn function_there(&self, ty: &Ty, offset: u64, depth: usize) -> bool {
        match self.strip(ty) {
            Ty::Pointer { to, .. } => offset == 0 && matches!(self.strip(&to), Ty::Function(_)),
            Ty::Array { of, .. } => self
                .size_of(&of)
                .filter(|size| *size > 0)
                .is_some_and(|size| self.function_there(&of, offset % size, depth + 1)),
            other => {
                depth < 16
                    && self.aggregate(&other).is_some_and(|def| {
                        def.fields.iter().any(|field| {
                            field.offset <= offset
                                && self.function_there(&field.ty, offset - field.offset, depth + 1)
                        })
                    })
            }
        }
    }

    /// The calls of `line` through members that point to functions.
    pub(super) fn member_calls(&mut self, line: &SourceLine) -> Vec<MemberCall> {
        let text = line.text.as_str();
        if self.planning
            || !matches!(self.abi.name, "sysv-x86_64" | "win64")
            || !text.contains("(*")
            || text.starts_with("//")
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (open, _) in text.match_indices("(*") {
            let Some((close, parts)) = group(text, open, b',') else {
                continue;
            };
            let [whole] = &parts[..] else {
                continue;
            };
            if !text[close + 1..].starts_with('(') {
                continue;
            }
            let loaded = whole.start + 1..whole.end;
            let held = self.pointer_loads.get(&text[loaded.clone()]).cloned();
            let (stays, chain) = match held {
                Some((base, offsets)) => (true, self.member_chain(&base, &offsets)),
                None => (
                    false,
                    self.loads(text, loaded)
                        .and_then(|(base, offsets)| self.member_chain(&base, &offsets)),
                ),
            };
            let (shown, name, callee, signature) = if let Some(chain) = chain {
                let callee = flow::Called::Entry(chain.offset);
                let held = &text[whole.start + 1..whole.end];
                // `(*v1)(x)` is `v1(x)` where `v1` is declared as what it is.
                let shown = match stays {
                    true => self.retyped.contains_key(held).then(|| self.display(held)),
                    false => Some(chain.shown),
                };
                (shown, chain.name, callee, chain.signature)
            } else if let Some((shown, signature)) = self
                .called_pointer(line, whole.start + 1..whole.end)
                .filter(|(_, signature)| self.in_text_order(signature))
            {
                let callee = flow::Called::Pointer;
                (Some(shown.clone()), shown, callee, signature)
            } else if let Some(chain) = self
                .global_chain(line, whole.start + 1..whole.end)
                .filter(|chain| self.in_text_order(&chain.signature))
            {
                let callee = flow::Called::Entry(chain.offset);
                (Some(chain.shown), chain.name, callee, chain.signature)
            } else {
                continue;
            };
            out.push(MemberCall {
                start: open,
                end: close + 1,
                shown,
                name,
                callee,
                signature,
                sites: self.printed_sites(line),
            });
        }
        out
    }

    /// How the variable or the global at `called` of `line` reads, whose
    /// value is what a call goes to, and the prototype of what it points to.
    fn called_pointer(
        &mut self,
        line: &SourceLine,
        called: std::ops::Range<usize>,
    ) -> Option<(String, Signature)> {
        let name = &line.text[called.clone()];
        if let Some((shown, ty, place)) = self.loaded_global(line, called.clone()) {
            let signature = self.function_pointed(&ty, "").filter(|_| place == called)?;
            return Some((shown, signature));
        }
        let token = line.tokens.iter().find(|token| {
            token.start as usize == called.start && usize::from(token.len) == name.len()
        })?;
        if !matches!(token.kind, TokenKind::Param | TokenKind::Local)
            // A register written over is not the parameter any more.
            || self.header_params.iter().any(|param| param == name) && self.written.contains(name)
        {
            return None;
        }
        let ty = self.vars.get(name)?.ty.clone();
        let signature = self.function_pointed(&ty, "")?;
        Some((self.typed_base(name, Some(&ty)), signature))
    }

    /// The pointer a global of `line` holds that is read in `within`: how it
    /// reads, its type, and where the text has it. `g_140005000`, or
    /// `*(uint64_t*)&table /* 0x5000 */`.
    fn loaded_global(
        &mut self,
        line: &SourceLine,
        within: std::ops::Range<usize>,
    ) -> Option<(String, Ty, std::ops::Range<usize>)> {
        const LOAD: &str = "*(uint64_t*)";
        let text = line.text.as_str();
        let mut inside = line.tokens.iter().filter(|token| {
            within.contains(&(token.start as usize))
                && matches!(
                    token.kind,
                    TokenKind::Param | TokenKind::Local | TokenKind::Global
                )
        });
        let (Some(token), None) = (inside.next(), inside.next()) else {
            return None;
        };
        if token.kind != TokenKind::Global {
            return None;
        }
        let mut place = token.start as usize..token.start as usize + usize::from(token.len);
        let name = text.get(place.clone())?;
        let bare = name.strip_prefix('&');
        let address = match token.entity {
            Some(EntityRef::Address { address }) => address,
            _ => u64::from_str_radix(bare.unwrap_or(name).strip_prefix("g_")?, 16).ok()?,
        };
        if bare.is_some() || text[..place.start].ends_with('&') {
            let before = text[..place.start].trim_end_matches('&');
            place.start = before.strip_suffix(LOAD)?.len();
            // `&table /* 0x5000 */`: where it is.
            let note = &text[place.end..];
            if let Some(rest) = note.strip_prefix(&format!(" /* 0x{address:x} */")) {
                place.end += note.len() - rest.len();
            }
        } else if !is_identifier(name)
            || self.spellings.get(name).is_some_and(|ty| ty != "uint64_t")
        {
            return None;
        }
        if place.start < within.start || place.end > within.end {
            return None;
        }
        let (shown, ty) = self.global(address, u64::from(self.abi.pointer_size))?;
        let start = self.enclosing(address)?.0;
        let whole = self.globals.get(&start)?.ty.clone();
        // An entry of a virtual table is a method, called by its own name.
        let table = self.name_at(start, &super::globals::names(self.set));
        if table.is_some_and(|name| name.contains("vftable"))
            || address != start && self.one_of_several(&whole, address - start, 0)
        {
            return None;
        }
        Some((shown, ty, place))
    }

    /// The members loaded through a global at `called`, the last a pointer
    /// to a function.
    fn global_chain(&mut self, line: &SourceLine, called: std::ops::Range<usize>) -> Option<Chain> {
        let (shown, ty, place) = self.loaded_global(line, called.clone())?;
        let bytes = u64::from(self.abi.pointer_size);
        let offsets = flow::loaded_through(&line.text, &called, place, bytes)?;
        if offsets.is_empty() {
            return None;
        }
        self.chain_from(shown, ty, &offsets)
    }

    /// The call instructions of `line`: [`sites`], or, where the lines were
    /// stored without them, those of the text made anew. The notes are the
    /// same whether a function was decompiled alone or in a sweep.
    fn printed_sites(&mut self, line: &SourceLine) -> Vec<u64> {
        let (Some(index), Some(neighbours)) = (self.line_index, self.neighbours) else {
            return sites(line);
        };
        if self.function.iter().any(|line| !line.call_sites.is_empty()) {
            return sites(line);
        }
        let printed = self.printed_calls.get_or_insert_with(|| {
            neighbours
                .printed_calls(self.entry, self.artifact, self.function.len())
                .unwrap_or_default()
        });
        printed
            .get(&index)
            .filter(|sites| sites.len() == 1)
            .cloned()
            .unwrap_or_default()
    }

    /// Whether where each parameter of `signature` and its result are is
    /// beyond doubt: integers, pointers, `float` and `double`, one register
    /// or stack slot each. How an object goes hangs on more than its
    /// members (a copy constructor, their alignment), and one before them
    /// moves the others: nothing is said against such a prototype.
    fn placeable(&self, signature: &Signature) -> bool {
        let plain =
            |ty: &Ty| self.scalar(ty).is_some() || integer_class(ty, &self.abi, &self.resolvers, 0);
        !signature.variadic
            && signature
                .calling_convention
                .as_deref()
                .is_none_or(|convention| convention != "vectorcall")
            && signature.params.iter().all(|(_, ty)| plain(ty))
            && signature
                .ret
                .as_ref()
                .is_none_or(|ty| matches!(self.strip(ty), Ty::Void) || plain(ty))
    }

    /// The bytes of RAX the function shown returns, by its prototype, or by
    /// its header where none is stated.
    fn returned_bytes(&self) -> u64 {
        if self.float_result.is_some() {
            return 0;
        }
        if let Some(bytes) = self.register_result {
            return bytes;
        }
        let header = self.function.iter().find(|line| {
            let text = &line.text;
            !text.starts_with([' ', '/', '}', '#']) && text.ends_with('{') && text.contains('(')
        });
        let Some(before) = header.and_then(|line| line.text.split('(').next()) else {
            return 8;
        };
        let name = before.trim_end();
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let spelled = name.trim_end_matches(word).trim();
        match spelled {
            "void" | "float" | "double" => 0,
            _ => integer_bytes(spelled).unwrap_or(8),
        }
    }

    /// Shows the callees of `calls` by the members they are, and the
    /// arguments their prototypes tell.
    pub(super) fn show_members(
        &mut self,
        text: &str,
        calls: &[MemberCall],
        edits: &mut Vec<LineEdit>,
    ) {
        for call in calls {
            self.register_call(text, call.end, &call.signature);
            if let Some(shown) = &call.shown {
                if !self.whole(call.start, call.end, edits)
                    || !own::replace(edits, text, call.start, call.end, shown.clone(), "field")
                {
                    continue;
                }
                self.computed_pointer(text, (call.start, call.end), &call.signature, edits);
            }
            // Shown last, by `system_v_arguments`.
            if self.numbers_apart(text, call).is_some() {
                continue;
            }
            self.declared_arguments(text, call.end, &call.signature, edits);
            if let Some((from, to, list)) = self.pointed_arguments(
                text,
                call.end,
                (call.callee, &call.name, &call.sites),
                &call.signature,
            ) && self.whole(from, to, edits)
            {
                // Added behind those the text lists: the source may call the
                // member as one of fewer parameters.
                let list = match from == to {
                    true => list.replace(", ", ", /*?*/ "),
                    false => list,
                };
                own::replace(edits, text, from, to, list, "argument");
            } else {
                self.fewer_arguments(text, call.end, &call.signature, false, edits);
            }
        }
        self.member_values(text, edits);
    }

    /// Keeps the call whose list starts at `after` of the line `text` where
    /// Microsoft x64 passes all `signature` has in registers
    /// ([`Context::register_calls`]), and its prototype
    /// ([`Context::pointed_results`]).
    pub(super) fn register_call(&self, text: &str, after: usize, signature: &Signature) {
        (self.pointed_results.borrow_mut())
            .entry(text.as_ptr() as usize)
            .or_default()
            .push(signature.clone());
        let hidden = match self.hidden_return(signature) {
            Ok(hidden) => usize::from(hidden.is_some()),
            Err(_) => return,
        };
        if self.abi.name == "win64" && !signature.variadic && signature.params.len() + hidden <= 4 {
            self.register_calls
                .borrow_mut()
                .insert((text.as_ptr() as usize, super::noted::nth(text, after)));
        }
    }

    /// Whether a parameter of `signature` is an object the caller copies to
    /// the stack under System V: one of more than 16 bytes, or any where the
    /// six integer registers do not hold all parameters, or a number past the
    /// eight XMM registers. The text lists what
    /// registers hold, `f(s, 7)` for `f(s, big, 7)`, and one of two registers
    /// may fill the count.
    fn passes_in_memory(&self, signature: &Signature) -> bool {
        const REGISTERS: u64 = 6;
        if self.abi.name != "sysv-x86_64" {
            return false;
        }
        let objects = signature
            .params
            .iter()
            .filter(|(_, ty)| self.aggregate(ty).is_some())
            .map(|(_, ty)| self.size_of(ty).unwrap_or(u64::MAX))
            .collect::<Vec<u64>>();
        let others = (signature.params.len() - objects.len()) as u64;
        let words = objects
            .iter()
            .fold(others, |sum, size| sum.saturating_add(size.div_ceil(8)));
        let numbers = signature
            .params
            .iter()
            .filter(|(_, ty)| {
                matches!(
                    self.strip(ty),
                    Ty::Base {
                        encoding: Encoding::Float,
                        size: 4 | 8,
                        ..
                    }
                )
            })
            .count();
        numbers > 8
            || objects.iter().any(|&size| size > 16)
            || !objects.is_empty() && words > REGISTERS
    }

    /// Notes that the call whose callee ends at `after` in `text` lists fewer
    /// arguments than its prototype has parameters, or cannot show one that
    /// goes on the stack. A `?` in the list says so already. `by_slot`: the
    /// slot of a class's table tells the callee, which a pointer in a
    /// structure does not: it may be of another type.
    pub(super) fn fewer_arguments(
        &self,
        text: &str,
        after: usize,
        signature: &Signature,
        by_slot: bool,
        edits: &mut Vec<LineEdit>,
    ) {
        let count = signature.params.len();
        let Some((_, close)) = super::argument_list(text, after) else {
            return;
        };
        if edits.iter().any(|edit| says_fewer(edit, close)) {
            return;
        }
        // Under System V the integers come first: `f(?, 1.0)`.
        let open = super::call_arguments(text, after)
            .unwrap_or_default()
            .iter()
            .any(|&(from, to)| super::more(&text[from..to]));
        let shown = self.shown_with(text, (after, close), edits);
        if !open && (shown.is_none_or(|shown| shown < count) || self.passes_in_memory(signature)) {
            // Where an object goes by value hangs on more than its members.
            let sure =
                by_slot && self.hidden_return(signature) == Ok(None) && self.placeable(signature);
            let parameters = format!("{count} parameter{}", if count == 1 { "" } else { "s" });
            let note = guesses::shows_fewer(&parameters, shown.filter(|_| sure));
            self.note_after(close + 1, format!(" {note}"), edits);
        }
    }

    /// How many arguments the list of `text` between the parentheses `open`
    /// and `close` shows with `edits` made ([`guesses::shown_arguments`]).
    pub(super) fn shown_with(
        &self,
        text: &str,
        (open, close): (usize, usize),
        edits: &[LineEdit],
    ) -> Option<usize> {
        // What is inserted before the list or behind it is none of it.
        let mut edits = edits.to_vec();
        edits.sort_by_key(|edit| (edit.start, edit.end));
        let list = edited(text, (open + 1, close), &edits)?;
        guesses::shown_arguments(&format!("({list})"), 0)
    }

    /// Counts anew the arguments the notes of [`guesses::shows_fewer`] among
    /// `edits` give, once all edits of `text` are known: a later one may show
    /// that what is in a register is not known (`/*xmm0*/ ?`).
    /// The note behind a list that was filled goes where it shows them all.
    pub(super) fn recount_shown(&self, text: &str, edits: &mut Vec<LineEdit>) {
        for index in 0..edits.len() {
            let Some((parameters, _)) = edits[index]
                .text
                .strip_prefix(" /* the prototype has ")
                .and_then(|note| note.split_once("; the call shows "))
            else {
                continue;
            };
            let shown = edits[index]
                .start
                .checked_sub(1)
                .and_then(|close| Some((guesses::opening(text, close)?, close)))
                .and_then(|list| self.shown_with(text, list, edits));
            let note = guesses::shows_fewer(parameters, shown);
            let count = parameters.split(' ').next().and_then(|n| n.parse().ok());
            if edits[index].kind != FILLED || count.is_none() || shown != count {
                edits[index].text = format!(" {note}");
                edits[index].kind = "argument";
            }
        }
        edits.retain(|edit| edit.kind != FILLED);
    }

    /// `return ((*f)(x)); /* tail call */` without the parentheses a call
    /// through a pointer has there.
    pub(super) fn returned_members(
        &self,
        text: &str,
        calls: &[MemberCall],
        edits: &mut Vec<LineEdit>,
    ) {
        for call in calls.iter().filter(|call| call.shown.is_some()) {
            let Some(code) = operand::code(text) else {
                continue;
            };
            let Some((_, close)) = super::argument_list(text, call.end) else {
                continue;
            };
            let (start, end) = wrapped(&code, call.start, close + 1);
            // The last one ends the call, after any note.
            let closing = end - (call.start - start);
            if start == call.start
                || !code[..start].ends_with("return ")
                || !code[closing..end].bytes().all(|byte| byte == b')')
                || edits.iter().any(|edit| {
                    edit.start < call.start && edit.end > start
                        || edit.start < end && edit.end > closing
                })
            {
                continue;
            }
            own::replace(edits, text, start, call.start, String::new(), "argument");
            own::replace(edits, text, closing, end, String::new(), "argument");
        }
    }

    /// `uint64_t v2 = *(uint64_t*)(*v1 + 8);`: the member whose value a
    /// variable takes to call it.
    fn member_values(&mut self, text: &str, edits: &mut Vec<LineEdit>) {
        if self.planning || self.pointer_loads.is_empty() {
            return;
        }
        let Some((before, value)) = text.split_once(" = ") else {
            return;
        };
        let name = before.rsplit([' ', '*']).next().unwrap_or(before);
        let Some((base, offsets)) = self.pointer_loads.get(name).cloned() else {
            return;
        };
        let start = before.len() + " = ".len();
        // Only the whole of a statement that is this load.
        let Some(value) = value.strip_suffix(';') else {
            return;
        };
        let end = start + value.len();
        if self.loads(text, start..end) != Some((base.clone(), offsets.clone())) {
            return;
        }
        // One with a cast in front is shown by what reads members.
        if offsets.len() > 1
            && value.starts_with('*')
            && let Some(chain) = self.member_chain(&base, &offsets)
            && self.whole(start, end, edits)
        {
            own::replace(edits, text, start, end, chain.shown, "field");
        }
    }

    /// The conversion before the call whose callee is `callee` of `text`
    /// where the text computes with the pointer its prototype returns.
    pub(super) fn computed_pointer(
        &self,
        text: &str,
        callee: (usize, usize),
        signature: &Signature,
        edits: &mut Vec<LineEdit>,
    ) {
        if let Some(insertion) = self.pointer_result(text, callee, signature)
            && !edits
                .iter()
                .any(|edit| edit.start < insertion.start && insertion.start < edit.end)
        {
            edits.push(insertion);
            edits.sort_by_key(|edit| (edit.start, edit.end));
        }
    }

    /// The arguments of the call listed at `spans` with those it shows as `?`
    /// that parameters of `signature` take, where the function shown received
    /// each itself: `f(s, ?, 1)` is `f(s, to, 1)`. A last `?` stands for all
    /// that follow, and `note` for what of it no parameter takes. A list that
    /// ends before the parameters do (`f(s, 0)`: nothing says that a number
    /// in XMM2 is passed) gets those that follow at its end.
    fn received_arguments(
        &self,
        text: &str,
        (spans, close): (Vec<(usize, usize)>, usize),
        (callee, sites): (flow::Called, &[u64]),
        signature: &Signature,
        note: Option<String>,
    ) -> Option<(usize, usize, String)> {
        let count = signature.params.len();
        let places = self.parameter_registers(signature);
        if places.len() != count || places.iter().enumerate().any(|(at, place)| at != place.1) {
            return None;
        }
        // System V lists the integers first.
        let floats = places
            .iter()
            .any(|(register, _)| register.starts_with("xmm"));
        if self.abi.name != "win64" && floats && spans.len() > 1 {
            return None;
        }
        let last = text[spans.last()?.0..spans.last()?.1].trim();
        // `f()` lists nothing: what is added stands between the brackets.
        let open = last == "?" || last.is_empty() && spans.len() == 1;
        let listed = spans.len() - usize::from(open);
        let mut list = Vec::new();
        let mut registers = Vec::new();
        for (index, &(register, _)) in places.iter().enumerate() {
            match spans[..listed].get(index) {
                Some(&(from, to)) if text[from..to].trim() != "?" => {
                    list.push((from, to, None));
                }
                span => {
                    let own = self.received(register, &signature.params[index].1)?;
                    registers.push(register);
                    let (from, to) = span.copied().unwrap_or((close, close));
                    list.push((from, to, Some(own)));
                }
            }
        }
        if registers.is_empty()
            || !self
                .neighbours?
                .handed_on(self.entry, sites, callee, &registers)
        {
            return None;
        }
        // One argument in the list, the rest as it is.
        if let [(from, to, Some(own))] = &list
            .iter()
            .filter(|(.., own)| own.is_some())
            .cloned()
            .collect::<Vec<_>>()[..]
            && *from != close
        {
            if last.is_empty() {
                return Some((*from, *to, own.clone()));
            }
            let start = from + text[*from..*to].find('?')?;
            return Some((start, start + 1, own.clone()));
        }
        // Those before the last `?` stay as they are shown.
        let first = list.iter().position(|(.., own)| own.is_some())?;
        if list[first..].iter().any(|(from, ..)| *from != close) {
            return None;
        }
        let own: Vec<&str> = list[first..]
            .iter()
            .filter_map(|(.., own)| own.as_deref())
            .collect();
        let all = count == crate::types::store::argument_registers(&self.abi).len()
            && (self.abi.name == "win64" || !floats);
        let rest = match note {
            Some(note) => note,
            None if all => String::new(),
            None => ", ?".to_owned(),
        };
        let &(from, to) = spans.last()?;
        if !open {
            return Some((close, close, format!(", {}", own.join(", "))));
        }
        let start = from + text[from..to].find('?').unwrap_or(0);
        Some((start, close, format!("{}{rest}", own.join(", "))))
    }

    /// The arguments of a direct call of `callee`, whose name ends at `after`
    /// in `text`, that the list lacks at its end (`f(s, ?)`, `f()`), where
    /// the function shown received each itself and hands it on
    /// ([`Self::received_arguments`]). One that the callee's code is not seen
    /// to read is marked: with link-time code generation cl passes none
    /// there, and the register holds what it held.
    pub(super) fn handed_arguments(
        &self,
        text: &str,
        after: usize,
        (callee, line): (u64, &SourceLine),
        signature: &Signature,
    ) -> Option<(usize, usize, String)> {
        let count = signature.params.len();
        if count == 0
            || signature.variadic
            || !self.neighbours?.readable()
            || self.folded(callee)
            || self.hidden_return(signature) != Ok(None)
            || self.has_namesakes(callee, count)
            || !super::calls::note_entries(text, after).is_empty()
        {
            return None;
        }
        let (spans, close) = super::argument_list(text, after)?;
        let shown = |&(from, to): &(usize, usize)| !matches!(text[from..to].trim(), "" | "?");
        let listed = spans.iter().take_while(|span| shown(span)).count();
        // Only the end of the list lacks something.
        if listed >= count || spans.len() > listed + 1 {
            return None;
        }
        let sites = direct(line);
        let called = (flow::Called::Function(callee), &sites[..]);
        let (start, stop, list) =
            self.received_arguments(text, (spans, close), called, signature, Some(String::new()))?;
        const MARK: &str = "/*?*/ ";
        let read = self.callee_reads(callee, count..count, true);
        let read = read.map_or(0, |read| read.registers);
        let places = self.parameter_registers(signature);
        let given = |&(register, index): &(&str, usize)| {
            (self.vars.get(register))
                .is_some_and(|own| self.given_as_it_is(&own.ty, &signature.params[index].1))
        };
        if !places.get(listed..)?.iter().all(given) {
            return None;
        }
        let is_read = |index: usize| {
            let register = places.get(index).map_or("", |place| place.0);
            let position = match register.strip_prefix("xmm") {
                Some(number) if self.abi.name == "win64" => number.parse().ok(),
                _ => (crate::types::store::argument_registers(&self.abi).iter())
                    .position(|name| *name == register),
            };
            position.is_some_and(|position| read >> position & 1 == 1)
        };
        let (before, own) = match list.strip_prefix(", ") {
            Some(own) => (", ", own),
            None => ("", &list[..]),
        };
        let own: Vec<String> = (own.split(", ").enumerate())
            .map(|(index, own)| {
                let mark = if is_read(listed + index) { "" } else { MARK };
                format!("{mark}{own}")
            })
            .collect();
        Some((start, stop, format!("{before}{}", own.join(", "))))
    }

    /// The registers `call` passes the parameters of its prototype in, where
    /// that or the text has numbers under System V: the text lists those after
    /// the integers, and not what the function received and passes on.
    fn numbers_apart(&self, text: &str, call: &MemberCall) -> Option<Vec<(&'static str, usize)>> {
        let signature = &call.signature;
        if self.abi.name != "sysv-x86_64"
            || signature.variadic
            || self.hidden_return(signature) != Ok(None)
        {
            return None;
        }
        let places = self.parameter_registers(signature);
        if places.len() != signature.params.len()
            || (places.iter().enumerate())
                .any(|(at, place)| at != place.1 || place.0.starts_with("stack_"))
        {
            return None;
        }
        let (spans, _) = super::argument_list(text, call.end)?;
        let number = |&(from, to): &(usize, usize)| super::calls::numeric(&text[from..to]);
        (spans.iter().any(number) || places.iter().any(|place| place.0.starts_with("xmm")))
            .then_some(places)
    }

    /// The arguments of the calls of [`Self::numbers_apart`] in the order of
    /// their prototypes. What the text lists past the parameters goes to the
    /// registers that may pass more. The list is one edit, so this comes after
    /// all that shows a part of it otherwise.
    pub(super) fn system_v_arguments(
        &self,
        text: &str,
        calls: &[MemberCall],
        edits: &mut Vec<LineEdit>,
    ) {
        for call in calls {
            if self.number_beside_stack(&call.signature) || self.object_apart(&call.signature) {
                self.raw_callee(text, call, edits);
            }
            let Some(places) = self.numbers_apart(text, call) else {
                continue;
            };
            // The code contradicts the prototype, which the line says.
            if (self.arguments_checked(text, call)).is_some_and(|note| note != UNCHECKED) {
                continue;
            }
            let Some((spans, close)) = super::argument_list(text, call.end) else {
                continue;
            };
            let (numbers, integers): (Vec<_>, Vec<_>) = (spans.iter().copied())
                .filter(|&(from, to)| !text[from..to].trim().is_empty())
                .partition(|&(from, to)| super::calls::numeric(&text[from..to]));
            match self.in_order(text, call, &integers, &numbers, &places, edits) {
                Some(list) if self.whole(call.end + 1, close, edits) => {
                    // `list` has what was inserted at either end of it.
                    edits.retain(|edit| {
                        edit.start != edit.end || edit.start != call.end + 1 && edit.start != close
                    });
                    own::replace(edits, text, call.end + 1, close, list, "argument");
                }
                _ => {
                    self.note_after(close + 1, format!(" /* {UNCHECKED} */"), edits);
                    self.raw_callee(text, call, edits);
                }
            }
        }
    }

    /// Shows what `call` calls as an address: its arguments are not in the
    /// order of the type. A variable that stays in the text has none.
    fn raw_callee(&self, text: &str, call: &MemberCall, edits: &mut Vec<LineEdit>) {
        let Some(callee) = &call.shown else {
            return;
        };
        let raw = format!("(*(uint64_t){callee})");
        own::replace(edits, text, call.start, call.end, raw, "member");
    }

    /// The list [`Self::system_v_arguments`] shows, of the `integers` and the
    /// `numbers` the text lists for parameters in the registers `places`. None
    /// where one of them is not known, or one listed past them is no value a
    /// note can hold.
    fn in_order(
        &self,
        text: &str,
        call: &MemberCall,
        integers: &[(usize, usize)],
        numbers: &[(usize, usize)],
        places: &[(&'static str, usize)],
        edits: &[LineEdit],
    ) -> Option<String> {
        const MARK: &str = "/*?*/ ";
        let known = |&(from, to): &(usize, usize)| !text[from..to].trim().ends_with('?');
        let mut entries = super::calls::note_entries(text, call.end);
        let (mut list, mut received) = (Vec::new(), Vec::new());
        let (mut taken, mut taken_numbers) = (0, 0);
        for (&(register, _), (_, ty)) in places.iter().zip(&call.signature.params) {
            let listed = if register.starts_with("xmm") {
                taken_numbers += 1;
                numbers.get(taken_numbers - 1)
            } else {
                taken += 1;
                integers.get(taken - 1)
            };
            if let Some(span) = listed.filter(|span| known(span)) {
                let shown = edited(text, *span, edits)?;
                let shown = shown.trim();
                list.push(shown.strip_prefix(MARK).unwrap_or(shown).to_owned());
            } else if let Some(noted) = (entries.iter())
                .position(|&(from, to)| text[from..to].split('=').next() == Some(register))
            {
                // What the call may pass there is what the parameter takes.
                let (from, to) = entries.remove(noted);
                let from = from + text[from..to].find('=')? + 1;
                let value = &text[from..to];
                let number = self.scalar(ty)?;
                if !self.holds_number(value, number) {
                    return None;
                }
                list.push(format!("{MARK}{}", edited(text, (from, to), edits)?.trim()));
            } else {
                list.push(self.received(register, ty)?);
                received.push(register);
            }
        }
        if !received.is_empty()
            && !(self.neighbours?).handed_on(self.entry, &call.sites, call.callee, &received)
        {
            return None;
        }
        let past = integers.get(taken..).unwrap_or_default();
        let past_numbers = numbers.get(taken_numbers..).unwrap_or_default();
        let registers = crate::types::store::argument_registers(&self.abi);
        let mut more = Vec::new();
        for (at, span) in (taken..).zip(past).filter(|(_, span)| known(span)) {
            more.push((registers.get(at)?.to_string(), span));
        }
        for (at, span) in (taken_numbers..)
            .zip(past_numbers)
            .filter(|(_, span)| known(span))
        {
            more.push((format!("xmm{at}"), span));
        }
        let mut more: Vec<String> = more
            .into_iter()
            .map(|(register, span)| {
                let shown = edited(text, *span, edits)?;
                let shown = shown.trim();
                // Only the value the caller received there, or a doubtful one,
                // is left over for sure.
                let raw = text[span.0..span.1].trim();
                if !shown.starts_with(MARK) && raw != register {
                    return None;
                }
                let shown = shown.strip_prefix(MARK).unwrap_or(shown);
                let shown = match shown.strip_prefix("/*") {
                    Some(marked) => marked.split_once("*/")?.1.trim_start(),
                    None => shown,
                };
                (!shown.contains("/*") && read_only(shown)).then(|| format!("{register}={shown}"))
            })
            .collect::<Option<_>>()?;
        for &span in &entries {
            more.push(edited(text, span, edits)?);
        }
        // Whether the callee takes more integers than the text knows of.
        let open = integers.iter().chain(numbers).any(|span| !known(span));
        if open {
            list.push("?".to_owned());
        }
        let mut list = list.join(", ");
        if !more.is_empty() {
            let space = if list.is_empty() { "" } else { " " };
            list.push_str(&format!("{space}/* {}? */", more.join(", ")));
        }
        Some(list)
    }

    /// How the value the function shown received in `register` reads where a
    /// call passes it on to a parameter of type `ty`.
    fn received(&self, register: &str, ty: &Ty) -> Option<String> {
        {
            // `?` for a parameter on the stack too.
            if register.starts_with("stack_") || self.written.contains(register) {
                return None;
            }
            // The header of the text may lack a parameter only handed on.
            if !self.whole_header && !self.header_params.iter().any(|name| name == register) {
                return None;
            }
            let own = self.vars.get(register)?;
            let boolean = |ty: &Ty| {
                matches!(
                    self.strip(ty),
                    Ty::Base {
                        encoding: Encoding::Bool,
                        ..
                    }
                )
            };
            let same = if register.starts_with("xmm") {
                let size = self.scalar(ty);
                size.is_some() && self.scalar(&own.ty) == size
            } else {
                // A narrower type of its own says nothing of the bytes the
                // callee may read above it, and C makes a `bool` of a
                // number by more than its low byte.
                integer_class(ty, &self.abi, &self.resolvers, 0)
                    && integer_class(&own.ty, &self.abi, &self.resolvers, 0)
                    && self.size_of(&own.ty)? >= self.size_of(ty)?
                    && (!boolean(ty) || boolean(&own.ty))
            };
            same.then(|| self.display(register))
        }
    }

    /// Keeps the arithmetic on the result of the call at `start..end` of
    /// `code` unsigned, where the prototype returns a signed number: what the
    /// machine adds or multiplies wraps, and in C an `int` does not.
    fn unsigned_result(
        &self,
        code: &str,
        (start, end): (usize, usize),
        signature: &Signature,
        edits: &mut Vec<LineEdit>,
    ) {
        const OPERATORS: [char; 9] = ['+', '-', '*', '/', '%', '<', '>', '|', '^'];
        let cast = match signature.ret.as_ref().map(|ty| self.strip(ty)) {
            Some(Ty::Base {
                encoding: Encoding::Signed,
                size: 4,
                ..
            }) => "(uint32_t)",
            Some(Ty::Base {
                encoding: Encoding::Signed,
                size: 8,
                ..
            }) => "(uint64_t)",
            _ => return,
        };
        let (before, after) = (code[..start].trim_end(), code[end..].trim_start());
        let computed = before.ends_with(OPERATORS) && !before.ends_with("||")
            || after.starts_with(OPERATORS) && !after.starts_with("||");
        // `(int32_t)f(x) > 5` says how the number is read.
        if computed
            && !before.ends_with("_t)")
            && !edits
                .iter()
                .any(|edit| edit.start < start && start < edit.end)
        {
            edits.push(LineEdit {
                start,
                end: start,
                text: cast.to_owned(),
                kind: "argument",
                was: String::new(),
            });
            edits.sort_by_key(|edit| (edit.start, edit.end));
        }
    }

    /// Notes what `line` does with the results of `calls` that their
    /// prototypes do not give: a value of nothing or of another register
    /// makes the text unproven, more bytes than there are get a note.
    /// `whole`: every line of the function, where known.
    pub(super) fn member_results(
        &self,
        line: &SourceLine,
        calls: &[MemberCall],
        whole: Option<(&[SourceLine], usize)>,
        void: bool,
        edits: &mut Vec<LineEdit>,
    ) {
        let place = whole;
        let whole = whole.map(|(lines, _)| lines);
        for call in calls {
            let Some(code) = operand::code(&line.text) else {
                continue;
            };
            let Some(close) = super::argument_list(&line.text, call.end).map(|(_, close)| close)
            else {
                continue;
            };
            if let Some(note) = (self.arguments_checked(&line.text, call)).or_else(|| {
                (self.number_beside_stack(&call.signature) || self.object_apart(&call.signature))
                    .then(|| UNCHECKED.to_owned())
            }) && (note != UNCHECKED
                || self.object_apart(&call.signature)
                || self.numbers_apart(&line.text, call).is_none())
            {
                // Fewer listed than there are parameters: already said.
                let unchecked = |edit: &LineEdit| says_fewer(edit, close);
                if note != UNCHECKED {
                    edits.retain(|edit| !unchecked(edit));
                }
                if !edits.iter().any(unchecked) {
                    self.note_after(close + 1, format!(" /* {note} */"), edits);
                }
            }
            let used = self.neighbours.and_then(|neighbours| {
                neighbours.result_use(self.entry, &call.sites, call.callee, self.abi.name)
            });
            if let Some(note) = self.number_checked(call, used, line, close, whole) {
                self.note_after(close + 1, format!(" /* {note} */"), edits);
            }
            let (start, end) = wrapped(&code, call.start, close + 1);
            self.unsigned_result(&code, (start, end), &call.signature, edits);
            // `v = f(x) + 1`: no more is known than that all of RAX is used.
            let whole_value = code[end..].trim_start().starts_with(';');
            let result = match taken(&code[..start]) {
                Taken::Returned | Taken::Assigned(_) if !whole_value => Taken::Bytes(8),
                Taken::Stored if !whole_value => Taken::Bytes(8),
                result => result,
            };
            let read = match result {
                Taken::Nothing => continue,
                Taken::Returned | Taken::Stored => None,
                Taken::Bytes(bytes) => Some(masked(&code[end..]).unwrap_or(8).min(bytes)),
                Taken::Assigned(name) => match self.spellings.get(name).map(String::as_str) {
                    Some("float" | "double") => continue,
                    _ => self.bytes_read(name, line, whole),
                },
            };
            let signature = &call.signature;
            let placeable = self.placeable(signature);
            let read_there =
                placeable && used.is_some_and(|used| matches!(used.first, Some(Read::Bytes(_))));
            let member = call.callee != flow::Called::Pointer;
            let unproven = match (&signature.ret, read_there, member) {
                (None | Some(Ty::Void), true, true) => Some(VOID_MEMBER),
                (None | Some(Ty::Void), true, false) => Some(VOID_POINTER),
                (None | Some(Ty::Void), false, true) => Some(MAYBE_VOID_MEMBER),
                (None | Some(Ty::Void), false, false) => Some(MAYBE_VOID_POINTER),
                _ if self.float_result(signature).is_none() => None,
                (_, true, true) => Some(FLOAT_MEMBER),
                (_, true, false) => Some(FLOAT_POINTER),
                (_, false, true) => Some(MAYBE_FLOAT_MEMBER),
                (_, false, false) => Some(MAYBE_FLOAT_POINTER),
            };
            // What of RAX the function returns is told by its own header.
            let own = self.returned_bytes();
            let returned = |used: ResultUse| used.returned(own);
            if let Some(unproven) = unproven {
                if matches!(result, Taken::Returned) {
                    // Such a call may not come back, and the return behind
                    // it be another function's.
                    if used.is_some_and(|used| returned(used) > 0) {
                        self.note_after(
                            close + 1,
                            " /* the prototype returns nothing in RAX; whether this function \
                             returns it could not be checked */"
                                .to_owned(),
                            edits,
                        );
                    }
                    continue;
                }
                // The variable an unread value is kept in goes.
                let unread = matches!(result, Taken::Assigned(_))
                    .then_some(place)
                    .flatten()
                    .and_then(|(lines, index)| {
                        let codes = self.result_codes(lines);
                        self.unread_result(lines, &codes, index, void)
                    });
                if let Some((from, to)) = unread {
                    own::replace(edits, &line.text, from, to, String::new(), "return");
                } else if self.unproven.get().is_none()
                    && used.is_none_or(|used| {
                        used.needed > 0 || used.possible > 0 || returned(used) > 0
                    })
                {
                    self.unproven.set(Some(unproven));
                }
                continue;
            }
            let Some(given) = signature
                .ret
                .as_ref()
                .filter(|ty| integer_class(ty, &self.abi, &self.resolvers, 0))
                .and_then(|ty| self.size_of(ty))
                .filter(|_| self.hidden_return(signature) == Ok(None))
                .filter(|bytes| *bytes < 8)
            else {
                continue;
            };
            let plural = if given == 1 { "" } else { "s" };
            let certain = match used.and_then(|used| used.first).filter(|_| placeable) {
                Some(Read::Bytes(bytes)) => Some((u64::from(bytes), "the code reads")),
                Some(Read::Returned) => self
                    .register_result
                    .map(|bytes| (bytes, "this function returns")),
                None => None,
            };
            // As far as is known, where the code was not seen the bytes of
            // the variable.
            let possible = match used {
                Some(used) => u64::from(used.needed.max(used.possible).max(returned(used))),
                None if matches!(result, Taken::Returned) && self.neighbours.is_some() => own,
                None => read.unwrap_or(0),
            };
            let note = match certain.filter(|(bytes, _)| *bytes > given) {
                Some((bytes, whom)) => {
                    format!("the prototype returns {given} byte{plural}; {whom} {bytes}")
                }
                None if possible > given => format!(
                    "whether the code reads more than the {given} byte{plural} the prototype \
                     returns could not be checked"
                ),
                None => continue,
            };
            self.note_after(close + 1, format!(" /* {note} */"), edits);
        }
    }

    /// What the code before `call` in `text` says against the registers its
    /// prototype has the parameters in: C converts a number to the type of
    /// the parameter, and the text would say that the callee gets that.
    fn arguments_checked(&self, text: &str, call: &MemberCall) -> Option<String> {
        let signature = &call.signature;
        if signature.variadic || self.hidden_return(signature) != Ok(None) {
            return Some(UNCHECKED.to_owned());
        }
        let Some((taken, kinds)) = self.parameters_taken(signature) else {
            return Some(UNCHECKED.to_owned());
        };
        let placeable = self.placeable(signature);
        let taken: Vec<(usize, &str, Option<u8>)> = taken
            .iter()
            .map(|(index, name, bytes)| (*index, name.as_str(), *bytes))
            .collect();
        let received = |name: &str| {
            let own = self.vars.get(name)?;
            Some(self.scalar(&own.ty).map_or(0, |bytes| bytes as u8))
        };
        let placed = self.neighbours.map_or(flow::Placed::Unknown, |neighbours| {
            neighbours.arguments_placed(
                self.entry,
                &call.sites,
                call.callee,
                &taken,
                self.abi.name,
                &received,
            )
        });
        let number = |bytes: u8| if bytes == 4 { "float" } else { "double" };
        let spans = super::call_arguments(text, call.end).unwrap_or_default();
        match placed {
            flow::Placed::OtherKind | flow::Placed::OtherNumber(..) if !placeable => {
                Some(UNCHECKED.to_owned())
            }
            flow::Placed::OtherKind => Some(
                "the code does not set the registers the prototype's parameters take".to_owned(),
            ),
            flow::Placed::OtherNumber(index, given) => Some(format!(
                "parameter {} of the prototype is a {}; the code passes a {}",
                index + 1,
                number(12 - given),
                number(given)
            )),
            // The text may know the number for one the parameter is.
            flow::Placed::AnyNumber(index)
                if !signature
                    .params
                    .get(index)
                    .and_then(|(_, ty)| self.scalar(ty))
                    .is_some_and(|bytes| {
                        let form = format!("/*{}*/", number(bytes as u8));
                        spans
                            .iter()
                            .any(|&(from, to)| text[from..to].contains(&form))
                    }) =>
            {
                Some(UNCHECKED.to_owned())
            }
            flow::Placed::Missing | flow::Placed::Unknown => Some(UNCHECKED.to_owned()),
            _ => (!self.same_kinds(text, &spans, &kinds)
                || self.part_of_a_number(text, &spans, signature))
            .then(|| UNCHECKED.to_owned()),
        }
    }

    /// Whether a `float` or `double` on the stack is given fewer bytes than
    /// it has: `/*low 8*/ v2`.
    fn part_of_a_number(
        &self,
        text: &str,
        spans: &[(usize, usize)],
        signature: &Signature,
    ) -> bool {
        self.abi.name == "win64"
            && spans
                .iter()
                .zip(&signature.params)
                .skip(4)
                .any(|(&(from, to), (_, ty))| {
                    let bits = text[from..to]
                        .split_once("/*low ")
                        .and_then(|(_, rest)| rest.split_once("*/")?.0.parse::<u64>().ok());
                    bits.zip(self.scalar(ty))
                        .is_some_and(|(bits, bytes)| bits < bytes * 8)
                })
    }

    /// Whether each argument at `spans` is of the kind (`kinds`: a number in
    /// an XMM register) of the parameter it stands for, as far as the text
    /// tells.
    fn same_kinds(&self, text: &str, spans: &[(usize, usize)], kinds: &[bool]) -> bool {
        let arguments: Vec<Option<bool>> = spans
            .iter()
            .map(|&(from, to)| {
                let argument = text[from..to].trim();
                let known = !matches!(argument, "" | "?");
                known.then(|| super::calls::numeric(argument))
            })
            .collect();
        if self.abi.name == "win64" {
            return arguments
                .iter()
                .zip(kinds)
                .take(4)
                .all(|(argument, kind)| argument.is_none_or(|number| number == *kind));
        }
        // More of a kind than there are parameters of it, where the other
        // has some left over.
        let passed = |number: bool| arguments.iter().filter(|&&one| one == Some(number)).count();
        let taken = |number: bool| kinds.iter().filter(|&&kind| kind == number).count();
        !(passed(false) > taken(false) && passed(true) < taken(true) || passed(true) > taken(true))
    }

    /// The registers the parameters of `signature` are in, each with the
    /// parameter's index and the bytes of a `float` or `double`; and for each
    /// part of one, in a register or not, whether it is a number in an XMM
    /// register. None where the convention for a type is not known here.
    #[allow(clippy::type_complexity)]
    fn parameters_taken(
        &self,
        signature: &Signature,
    ) -> Option<(Vec<(usize, String, Option<u8>)>, Vec<bool>)> {
        let registers = crate::types::store::argument_registers(&self.abi);
        let win64 = self.abi.name == "win64";
        let (mut taken, mut kinds) = (Vec::new(), Vec::new());
        let (mut integers, mut numbers) = (0, 0);
        for (index, (_, ty)) in signature.params.iter().enumerate() {
            let scalar = self.scalar(ty).map(|bytes| bytes as u8);
            let integer = integer_class(ty, &self.abi, &self.resolvers, 0);
            let parts = if scalar.is_some() || integer {
                vec![scalar.is_some()]
            } else {
                let Ty::Named {
                    kind: DefKind::Struct | DefKind::Union,
                    name,
                } = self.strip(ty)
                else {
                    return None;
                };
                let size = self.size_of(ty)?;
                match size {
                    _ if name.starts_with("__m") => return None,
                    // Its address, or its bytes.
                    _ if win64 => vec![false],
                    17.. => continue,
                    _ if self.unaligned(ty, 0, 0) => continue,
                    _ => {
                        let mut parts = [None; 2];
                        if !self.eightbytes(ty, 0, &mut parts, 0) {
                            return None;
                        }
                        parts
                            .into_iter()
                            .take(size.div_ceil(8) as usize)
                            .map(|part| part.unwrap_or(true))
                            .collect()
                    }
                }
            };
            if win64 {
                let number = parts[0];
                kinds.push(number);
                if let Some(register) = registers.get(index) {
                    let name = if number {
                        format!("xmm{index}")
                    } else {
                        (*register).to_owned()
                    };
                    taken.push((index, name, scalar));
                }
                continue;
            }
            // An object goes in registers whole or not at all.
            let count = |number: bool| parts.iter().filter(|&&part| part == number).count();
            let fits = integers + count(false) <= registers.len() && numbers + count(true) <= 8;
            for number in parts {
                kinds.push(number);
                if !fits {
                    continue;
                }
                let name = if number {
                    numbers += 1;
                    format!("xmm{}", numbers - 1)
                } else {
                    integers += 1;
                    registers[integers - 1].to_owned()
                };
                taken.push((index, name, scalar));
            }
        }
        Some((taken, kinds))
    }

    /// Whether an object of type `ty`, `at` bytes into another, has a member
    /// that is not aligned: such an object is passed on the stack.
    fn unaligned(&self, ty: &Ty, at: u64, depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        if self.scalar(ty).is_some() || integer_class(ty, &self.abi, &self.resolvers, 0) {
            return (self.size_of(ty)).is_some_and(|size| !at.is_multiple_of(size));
        }
        match self.strip(ty) {
            Ty::Array {
                of,
                count: Some(count),
            } => self.size_of(&of).is_some_and(|size| {
                // (Nothing of size 0 is out of place, nor are 16 of 16 of it.)
                size > 0
                    && (0..count.min(16))
                        .any(|index| self.unaligned(&of, at + index * size, depth + 1))
            }),
            other => self.aggregate(&other).is_some_and(|def| {
                (def.fields.iter())
                    .filter(|field| field.bits.is_none())
                    .any(|field| self.unaligned(&field.ty, at + field.offset, depth + 1))
            }),
        }
    }

    /// The System V class of each eight bytes of an object of type `ty` that
    /// stands `at` bytes into it: in `parts`, whether an XMM register takes
    /// them. False where a type is not known here.
    fn eightbytes(&self, ty: &Ty, at: u64, parts: &mut [Option<bool>; 2], depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        let number = self.scalar(ty).is_some();
        if number || integer_class(ty, &self.abi, &self.resolvers, 0) {
            let Some(part) = parts.get_mut((at / 8) as usize) else {
                return false;
            };
            *part = Some(part.unwrap_or(true) && number);
            return true;
        }
        match self.strip(ty) {
            Ty::Array {
                of,
                count: Some(count),
            } => {
                let Some(size) = self.size_of(&of).filter(|size| *size > 0) else {
                    return false;
                };
                count <= 16
                    && (0..count)
                        .all(|index| self.eightbytes(&of, at + index * size, parts, depth + 1))
            }
            other => self.aggregate(&other).is_some_and(|def| {
                def.fields
                    .iter()
                    .all(|field| self.eightbytes(&field.ty, at + field.offset, parts, depth + 1))
            }),
        }
    }

    fn note_after(&self, at: usize, note: String, edits: &mut Vec<LineEdit>) {
        if edits.iter().any(|edit| edit.start < at && at < edit.end) {
            return;
        }
        edits.push(LineEdit {
            start: at,
            end: at,
            text: note,
            kind: "argument",
            was: String::new(),
        });
        edits.sort_by_key(|edit| (edit.start, edit.end));
    }

    /// What the code after `call` says against the number its prototype
    /// returns, or against that it returns none.
    fn number_checked(
        &self,
        call: &MemberCall,
        used: Option<ResultUse>,
        line: &SourceLine,
        close: usize,
        whole: Option<&[SourceLine]>,
    ) -> Option<String> {
        let signature = &call.signature;
        let name = |bytes: u64| if bytes == 4 { "float" } else { "double" };
        if self.hidden_return(signature) != Ok(None) {
            return None;
        }
        let certain = used
            .and_then(|used| used.first_number)
            .filter(|_| self.placeable(signature));
        let returned = |used: &ResultUse| self.float_result.filter(|_| used.number_returned);
        if let Some(given) = self.float_result(signature) {
            let used = used?;
            return match certain {
                Some(Read::Bytes(read)) if u64::from(read) != given => Some(format!(
                    "the prototype returns a {}; the code reads a {}",
                    name(given),
                    name(read.into())
                )),
                Some(Read::Returned) if self.float_result.is_some_and(|own| own != given) => {
                    Some(format!(
                        "the prototype returns a {}; this function returns it as a {}",
                        name(given),
                        name(12 - given)
                    ))
                }
                _ if returned(&used).is_some_and(|own| own != given)
                    || used.number_read && used.number.map(u64::from) != Some(given) =>
                {
                    Some(format!(
                        "whether the code reads the {} the prototype returns could not be checked",
                        name(given)
                    ))
                }
                _ => None,
            };
        }
        if self.returned_in_xmm0(signature, 4) || self.returned_in_xmm0(signature, 8) {
            return None;
        }
        match certain {
            Some(Read::Bytes(_)) => {
                return Some("the prototype returns no float; the code reads XMM0".to_owned());
            }
            // One that returns nothing may not come back, as above.
            Some(Read::Returned)
                if self.float_result.is_some()
                    && !matches!(signature.ret, None | Some(Ty::Void)) =>
            {
                return Some(
                    "the prototype returns no float; this function returns XMM0".to_owned(),
                );
            }
            _ => {}
        }
        // The text may hand XMM0 on where no code reads it.
        let next = whole.and_then(|lines| {
            let at = lines.iter().position(|other| std::ptr::eq(other, line))?;
            lines.get(at + 1)
        });
        let handed_on = || {
            [line.text.get(close..), next.map(|next| next.text.as_str())]
                .into_iter()
                .flatten()
                .any(|text| text.contains("__result_xmm0()"))
        };
        (used.is_some_and(|used| used.number_read || returned(&used).is_some()) || handed_on())
            .then(|| {
                "the prototype returns no float; whether the code reads XMM0 could not be checked"
                    .to_owned()
            })
    }

    /// The most bytes of the variable `name`, which `line` writes, that the
    /// other lines read, by the casts before it. None where one says nothing.
    fn bytes_read(
        &self,
        name: &str,
        line: &SourceLine,
        whole: Option<&[SourceLine]>,
    ) -> Option<u64> {
        let declared = integer_bytes(self.spellings.get(name)?)?;
        let mut most = 0;
        for other in whole? {
            if std::ptr::eq(other, line) || other.text.starts_with("//") {
                continue;
            }
            let code = operand::code(&other.text)?;
            for (at, _) in code.match_indices(name) {
                let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
                let bytes = code.as_bytes();
                if at > 0 && word(bytes[at - 1])
                    || bytes.get(at + name.len()).is_some_and(|&byte| word(byte))
                {
                    continue;
                }
                let after = &code[at + name.len()..];
                if after.starts_with(" = ") || own::declares(&code, name) {
                    continue;
                }
                // `(v1 & 0xff)` keeps what the mask does.
                let cast = code[..at]
                    .strip_suffix(')')
                    .and_then(|before| before.rsplit_once('('))
                    .and_then(|(_, cast)| integer_bytes(cast));
                most = most.max(cast.or(masked(after)).unwrap_or(declared).min(declared));
            }
        }
        // As many as a register holds where the text says no less: a copy
        // of all of it is made of a part too.
        (most < 8).then_some(most)
    }

    /// Takes the marks of an argument the callee may not take off those that
    /// the prototype `signature` of the callee lists, in the call whose
    /// callee ends at `after`: `/*?*/ v1 /* or xmm1=v2 */` is `v1` where the
    /// parameter is an integer or a pointer, and `v2` where it is a number
    /// ([`Self::declared_number`]). A parameter that is no integer moves the
    /// integers after it under System V.
    pub(super) fn declared_arguments(
        &self,
        text: &str,
        after: usize,
        signature: &Signature,
        edits: &mut Vec<LineEdit>,
    ) {
        const MARK: &str = "/*?*/ ";
        if signature.variadic || self.hidden_return(signature) != Ok(None) {
            return;
        }
        let Some((spans, _)) = super::argument_list(text, after) else {
            return;
        };
        for (index, ((from, to), (_, ty))) in spans.into_iter().zip(&signature.params).enumerate() {
            let stripped = self.strip(ty);
            let integer = match &stripped {
                Ty::Pointer { .. }
                | Ty::Named {
                    kind: DefKind::Enum,
                    ..
                } => true,
                Ty::Base { encoding, .. } => !matches!(encoding, Encoding::Float | Encoding::Other),
                _ => false,
            };
            let at = to - text[from..to].trim_start().len();
            if text[at..to].trim() == "?" || !integer && self.abi.name != "win64" {
                return;
            }
            if !integer {
                if let Some(size) = self.number(ty)
                    && let Some(rest) = text[at..to].trim_end().strip_prefix(MARK)
                {
                    let start = at + MARK.len();
                    self.declared_number(
                        text,
                        (at, start, start + rest.len()),
                        (index, size),
                        edits,
                    );
                }
                continue;
            }
            let mut take = |from: usize, to: usize| {
                if self.whole(from, to, edits) {
                    own::replace(edits, text, from, to, String::new(), "argument");
                }
            };
            if text[at..to].starts_with(MARK) {
                take(at, at + MARK.len());
            }
            if let Some(note) = text[at..to].rfind(OTHER_REGISTER).map(|note| at + note)
                && text[note..to].trim_end().ends_with("*/")
            {
                take(note, note + text[note..to].trim_end().len());
            }
        }
    }

    /// Shows the number alone in the argument at `at..end`, whose value
    /// starts at `start` (`v1 /* or xmm1=v2 */`), where the parameter
    /// `index` takes a `float` or `double` of `size` bytes: Microsoft x64
    /// passes it in the XMM register of its position. The text stays where
    /// the register is not known to hold such a number, or the integer does
    /// more than give a value.
    fn declared_number(
        &self,
        text: &str,
        (at, start, end): (usize, usize, usize),
        (index, size): (usize, u64),
        edits: &mut Vec<LineEdit>,
    ) {
        let Some(note) = text[start..end]
            .rfind(OTHER_REGISTER)
            .map(|note| start + note)
        else {
            return;
        };
        let named = note + OTHER_REGISTER.len() - "xmm".len();
        let Some(close) = text[named..end].strip_suffix(" */").map(str::len) else {
            return;
        };
        let close = named + close;
        let (register, value) = match text[named..close].split_once('=') {
            Some((register, _)) => (register, named + register.len() + 1),
            None => (&text[named..close], named),
        };
        let shown = &text[value..close];
        let literal = match shown.strip_suffix('f') {
            Some(number) => size == 4 && number.contains('.') && number.parse::<f32>().is_ok(),
            None => size == 8 && shown.contains('.') && shown.parse::<f64>().is_ok(),
        };
        if register != format!("xmm{index}")
            || !literal && !self.holds_number(shown, size)
            || value == named && !self.declares(register)
            || !super::pure_argument(&text[start..note])
            || !self.whole(at, value, edits)
            || !self.whole(close, end, edits)
        {
            return;
        }
        if value == named {
            own::replace(edits, text, at, end, self.display(register), "argument");
        } else {
            own::replace(edits, text, at, value, String::new(), "argument");
            own::replace(edits, text, close, end, String::new(), "argument");
        }
    }

    /// What of the arguments of a call through a pointer reads as the
    /// prototype `signature` of what it points to says; see
    /// [`Self::virtual_calls`].
    pub(super) fn pointed_arguments(
        &self,
        text: &str,
        after: usize,
        (callee, name, sites): (flow::Called, &str, &[u64]),
        signature: &Signature,
    ) -> Option<(usize, usize, String)> {
        let count = signature.params.len();
        // An object returned in memory has an argument the prototype does
        // not list.
        if count == 0 || signature.variadic || self.hidden_return(signature) != Ok(None) {
            return None;
        }
        let note = self.past(text, sites, (callee, name), after, signature);
        let (spans, close) = super::argument_list(text, after)?;
        let unknown = |&(from, to): &(usize, usize)| text[from..to].trim() == "?";
        // A `?` after every parameter is only what `note` is about.
        if spans.iter().take(count).any(unknown) {
            // `f(x, ? /* rdx=v1? */)`: not what it was called with.
            if spans.last().is_some_and(unknown) && listed_arguments(text, after)?.0 >= spans.len()
            {
                return None;
            }
            return self.received_arguments(text, (spans, close), (callee, sites), signature, note);
        }
        if spans.len() < count {
            // A note in the list names registers that may be the others.
            let noted = !super::calls::note_entries(text, after).is_empty();
            return (!noted)
                .then(|| {
                    self.received_arguments(
                        text,
                        (spans, close),
                        (callee, sites),
                        signature,
                        Some(String::new()),
                    )
                })
                .flatten();
        }
        let note = note?;
        let &(_, end) = spans.get(count - 1)?;
        let listed = |&(from, to): &(usize, usize)| {
            let argument = text[from..to].trim();
            !argument.is_empty() && argument != "?"
        };
        let extra = spans[count..].iter().filter(|span| listed(span));
        (spans[..count].iter().all(listed)
            && extra
                .clone()
                .all(|&(from, to)| super::pure_argument(&text[from..to])))
        .then_some((end, close, note))
    }
}
