//! Calls through members that are pointers to functions.
//!
//! `(**(uint64_t*)(*v5 + 8))(v5, 3)` calls what the second member of the
//! structure `*v5` points to. Where the types say that this member points to
//! a function, the call reads `v5->ops->move(v5, 3)`, and the member's
//! prototype says of the arguments and the result what that of a direct call
//! does. The code is not asked for it: what it shows otherwise stays in the
//! text, with a note.

use super::{
    Context, LineEdit, integer_class, is_identifier, listed_arguments, operand, own, virtuals,
};
use crate::annotations::inferred_names::group;
use crate::decompile::SourceLine;
use crate::types::flow;
use crate::types::model::{Encoding, Signature, Ty};

/// The value of a call through a member whose prototype returns nothing.
const VOID_MEMBER: &str = "a value is taken from a call through a member whose prototype \
     returns none";

/// What a call through a member whose prototype returns a `float` or
/// `double` leaves in RAX.
const FLOAT_MEMBER: &str = "an integer is taken from a call through a member whose \
     prototype returns a float";

/// A call through a member that points to a function.
#[derive(Debug, Clone)]
pub(super) struct MemberCall {
    /// The callee in the text, with its parentheses.
    pub start: usize,
    pub end: usize,
    /// How the callee reads; None where it stays, a variable that holds the
    /// member's value.
    shown: Option<String>,
    /// The member's name.
    name: String,
    /// The bytes from the start of the table to it.
    offset: i64,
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
        let bytes = u64::from(self.abi.pointer_size);
        let mut ty = self.vars.get(name)?.ty.clone();
        let mut shown = self.typed_base(name, Some(&ty));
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
            let Some(chain) = chain else {
                continue;
            };
            out.push(MemberCall {
                start: open,
                end: close + 1,
                shown: (!stays).then_some(chain.shown),
                name: chain.name,
                offset: chain.offset,
                signature: chain.signature,
                sites: sites(line),
            });
        }
        out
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
            if let Some(shown) = &call.shown {
                if !self.whole(call.start, call.end, edits)
                    || !own::replace(edits, text, call.start, call.end, shown.clone(), "field")
                {
                    continue;
                }
                self.computed_pointer(text, (call.start, call.end), &call.signature, edits);
            }
            let callee = flow::Called::Entry(call.offset);
            if let Some((from, to, list)) = self.pointed_arguments(
                text,
                call.end,
                (callee, &call.name, &call.sites),
                &call.signature,
            ) && self.whole(from, to, edits)
            {
                own::replace(edits, text, from, to, list, "argument");
            }
        }
        self.member_values(text, edits);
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
    /// that follow, and `note` for what of it no parameter takes.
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
        let open = text[spans.last()?.0..spans.last()?.1].trim() == "?";
        let listed = spans.len() - usize::from(open);
        let mut list = Vec::new();
        let mut registers = Vec::new();
        for (index, &(register, _)) in places.iter().enumerate() {
            match spans[..listed].get(index) {
                Some(&(from, to)) if text[from..to].trim() != "?" => {
                    list.push((from, to, None));
                }
                span => {
                    if span.is_none() && !open {
                        return None;
                    }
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
        let start = from + text[from..to].find('?')?;
        Some((start, close, format!("{}{rest}", own.join(", "))))
    }

    /// How the value the function shown received in `register` reads where a
    /// call passes it on to a parameter of type `ty`.
    fn received(&self, register: &str, ty: &Ty) -> Option<String> {
        {
            // `?` for a parameter on the stack too.
            if register.starts_with("stack_") || self.written.contains(register) {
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
            if !self.same_registers(&line.text, call) {
                self.note_after(
                    close + 1,
                    " /* the code does not set the registers the prototype's parameters take */"
                        .to_owned(),
                    edits,
                );
            }
            let (start, end) = wrapped(&code, call.start, close + 1);
            // `v = f(x) + 1`: no more is known than that all of RAX is used.
            let whole_value = code[end..].trim_start().starts_with(';');
            let result = match taken(&code[..start]) {
                Taken::Returned | Taken::Assigned(_) if !whole_value => Taken::Bytes(8),
                Taken::Stored if !whole_value => Taken::Bytes(8),
                result => result,
            };
            let read = match result {
                Taken::Nothing => {
                    self.read_as_number(line, call, close, whole, edits);
                    continue;
                }
                // What the function returns is told by its own header.
                Taken::Returned => continue,
                Taken::Stored => None,
                Taken::Bytes(bytes) => Some(masked(&code[end..]).unwrap_or(8).min(bytes)),
                Taken::Assigned(name) => match self.spellings.get(name).map(String::as_str) {
                    Some("float" | "double") => continue,
                    _ => self.bytes_read(name, line, whole),
                },
            };
            let signature = &call.signature;
            let unproven = match &signature.ret {
                None | Some(Ty::Void) => Some(VOID_MEMBER),
                _ if self.float_result(signature).is_some() => Some(FLOAT_MEMBER),
                _ => None,
            };
            if let Some(unproven) = unproven {
                // The variable an unread value is kept in goes.
                let unread = matches!(result, Taken::Assigned(_))
                    .then_some(place)
                    .flatten()
                    .and_then(|(lines, index)| {
                        let codes: Vec<Option<String>> =
                            lines.iter().map(|line| operand::code(&line.text)).collect();
                        self.unread_result(lines, &codes, index, void)
                    });
                if let Some((from, to)) = unread {
                    own::replace(edits, &line.text, from, to, String::new(), "return");
                } else if self.unproven.get().is_none() {
                    self.unproven.set(Some(unproven));
                }
                continue;
            }
            let Some(returned) = signature
                .ret
                .as_ref()
                .filter(|ty| integer_class(ty, &self.abi, &self.resolvers, 0))
                .and_then(|ty| self.size_of(ty))
                .filter(|_| self.hidden_return(signature) == Ok(None))
            else {
                continue;
            };
            if let Some(read) = read
                && read > returned
                && returned < 8
            {
                let plural = if returned == 1 { "" } else { "s" };
                self.note_after(
                    close + 1,
                    format!(
                        " /* the prototype returns {returned} byte{plural}; the code reads {read} */"
                    ),
                    edits,
                );
            }
        }
    }

    /// Whether each argument `call` lists stands in a register of the kind
    /// its parameter takes: C converts one of the other kind, and the text
    /// would say that the callee gets that.
    fn same_registers(&self, text: &str, call: &MemberCall) -> bool {
        let signature = &call.signature;
        if signature.variadic || self.hidden_return(signature) != Ok(None) {
            return true;
        }
        let Some(spans) = super::call_arguments(text, call.end) else {
            return true;
        };
        let arguments: Vec<Option<bool>> = spans
            .iter()
            .map(|&(from, to)| {
                let argument = text[from..to].trim();
                let known = !matches!(argument, "" | "?");
                known.then(|| super::calls::numeric(argument))
            })
            .collect();
        let kinds: Vec<bool> = signature
            .params
            .iter()
            .map(|(_, ty)| self.scalar(ty).is_some())
            .collect();
        if self.abi.name == "win64" {
            return arguments
                .iter()
                .zip(&kinds)
                .take(4)
                .all(|(argument, kind)| argument.is_none_or(|number| number == *kind));
        }
        // More of a kind than there are parameters of it, where the other
        // has some left over.
        let passed = |number: bool| arguments.iter().filter(|&&one| one == Some(number)).count();
        let taken = |number: bool| kinds.iter().filter(|&&kind| kind == number).count();
        !(passed(false) > taken(false) && passed(true) < taken(true) || passed(true) > taken(true))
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

    /// The note on a call whose result the next line reads in XMM0, under a
    /// prototype that returns none there.
    fn read_as_number(
        &self,
        line: &SourceLine,
        call: &MemberCall,
        close: usize,
        whole: Option<&[SourceLine]>,
        edits: &mut Vec<LineEdit>,
    ) {
        let next = whole.and_then(|lines| {
            let at = lines.iter().position(|other| std::ptr::eq(other, line))?;
            lines.get(at + 1)
        });
        let read = [line.text.get(close..), next.map(|next| next.text.as_str())]
            .into_iter()
            .flatten()
            .any(|text| text.contains("__result_xmm0()"));
        if read
            && !self.returned_in_xmm0(&call.signature, 4)
            && !self.returned_in_xmm0(&call.signature, 8)
            && self.hidden_return(&call.signature) == Ok(None)
        {
            self.note_after(
                close + 1,
                " /* the prototype returns no float; the code reads XMM0 */".to_owned(),
                edits,
            );
        }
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
        if spans.iter().any(unknown) {
            // `f(x, ? /* rdx=v1? */)`: not what it was called with.
            if spans.last().is_some_and(unknown) && listed_arguments(text, after)?.0 >= spans.len()
            {
                return None;
            }
            return self.received_arguments(text, (spans, close), (callee, sites), signature, note);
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
