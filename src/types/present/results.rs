//! Members read and written right through the result of a call:
//! `*(uint32_t*)(f(x) + 8)` is `f(x)->count` where the prototype of `f` says
//! what it returns the address of, and `f(x).count` where that is a
//! reference ([`references`](super::references) spells it so). The call
//! itself stays as it is, once and where it was.

use super::*;

/// Stands for the call while its member is looked for.
const CALL: &str = "\u{1}";

impl Context<'_> {
    /// Shows the loads and stores of the line through the address a call
    /// returns as the members they reach.
    pub(super) fn result_places(&mut self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        let text = line.text.as_str();
        if !matches!(self.abi.name, "sysv-x86_64" | "win64") || !text.contains("*)") {
            return;
        }
        let Some(code) = operand::code(text) else {
            return;
        };
        for token in &line.tokens {
            let Some(callee) = called(token) else {
                continue;
            };
            let name = token.start as usize;
            self.result_place(
                (text, &code),
                (name, name + usize::from(token.len)),
                callee,
                edits,
            );
        }
    }

    /// Whether a function merged with the one at `callee` returns something
    /// else.
    pub(super) fn result_differs(&self, callee: u64) -> bool {
        self.set
            .get(store::SIGNATURE, &annotations::address_key(callee))
            .is_some_and(|entry| store::unpack(&entry.value)["folded_return_differs"] == true)
    }

    /// Whether the debug information or a user states what the function at
    /// `callee` returns, so that whoever has them can read the type of a
    /// call that no declaration names. What another tool's export says, and
    /// debug information forced on another build, is no such statement.
    pub(super) fn result_stated(&self, callee: u64) -> bool {
        let callee = self.bound_callees.get(&callee).copied().unwrap_or(callee);
        match (self.set).get(store::SIGNATURE, &annotations::address_key(callee)) {
            Some(entry) => stated_type(self.set, &store::unpack(&entry.value)),
            // The name the debug information decorates.
            None => (self.public_prototype(callee)).is_some_and(|stated| stated.ret.is_some()),
        }
    }

    fn result_place(
        &mut self,
        (text, code): (&str, &str),
        name: (usize, usize),
        callee: u64,
        edits: &mut Vec<LineEdit>,
    ) -> Option<()> {
        if !code.get(name.1..)?.starts_with('(') {
            return None;
        }
        let call = call_start(code, name.0);
        let after = operand::enclosing(code, name.1 + 1, name.1 + 1).ok()??.1 + 1;
        // `*(T*)(f(x) + 8)` or `*(T*)f(x)`.
        let before = code[..call].strip_suffix("(uint64_t)");
        let before = before.unwrap_or(&code[..call]);
        // What stands in between is a note on the call.
        let plus = code.len() - code[after..].trim_start().len();
        let sum = code[plus..]
            .strip_prefix("+ ")
            .and_then(|rest| rest.split_once(')'))
            .and_then(|(number, _)| Some((operand::number(number)?, number.len())))
            .and_then(|(offset, length)| Some((before.strip_suffix('(')?, offset, length)));
        let (before, offset, end, note) = match sum {
            Some((before, offset, length)) => {
                let end = plus + 2 + length + 1;
                (before, offset, end, text[after..plus].trim_end())
            }
            None => (before, 0, after, ""),
        };
        let (open, spelled) = operand::conversion(before, before.len())?;
        let spelled = spelled.strip_suffix('*')?.trim_end();
        let start = open.checked_sub(1)?;
        if !code[..open].ends_with('*')
            || !unary_star(&code[..open])
            || code[..start].ends_with(['&', '*'])
            || code[end..].starts_with(['[', '(', '.'])
            || code[end..].starts_with("->")
        {
            return None;
        }
        let signature = self.callee_signature(callee)?;
        if self.result_differs(callee) {
            return None;
        }
        let returned = flow::Stated::result(self, &signature)?;
        let Ty::Pointer { to, reference, .. } = self.strip(&returned) else {
            return None;
        };
        let size = fields::spelling_bytes(spelled)?;
        let read = self.read_of(spelled)?;
        if spelled.ends_with("128_t") || spelled.starts_with("__m128") {
            return None;
        }
        // What lies behind it may be of a class derived from it.
        if offset.checked_add(size)? > self.size_of(&to)? {
            return None;
        }
        // The conversion of the address goes; any other change there stays.
        let converted =
            |edit: &LineEdit| edit.kind == "call_result" && edit.start == call && edit.end == call;
        if edits.iter().any(|edit| {
            !converted(edit)
                && (edit.start < call && start < edit.end
                    || edit.start < end && after < edit.end
                    || edit.start == edit.end && [start, call, after, end].contains(&edit.start))
        }) {
            return None;
        }
        let offset = i64::try_from(offset).ok()?;
        let (member, ty) = self.reading(text, (start, end), Some(read), |context| {
            context.member(CALL, &to, offset, size)
        })?;
        if self.is_bool(&ty)
            || self.aggregate(&ty).is_some()
            || reference && !member.starts_with(CALL)
            || spelled.ends_with('*') && !matches!(self.strip(&ty), Ty::Pointer { .. })
        {
            return None;
        }
        let shown = self.exact(text, start, end, member, &ty, read, spelled);
        // Nothing else may show the place by the name of what stands for
        // the call.
        let here = |from: usize, to: usize| (from, to) == (start, end);
        let plain = self.plain.borrow().len();
        self.plain
            .borrow_mut()
            .retain(|pointer| !here(pointer.start, pointer.end));
        self.places
            .borrow_mut()
            .retain(|place| !here(place.start, place.end));
        self.float_reads
            .borrow_mut()
            .retain(|read| !here(read.start, read.end));
        if self.plain.borrow().len() != plain {
            return None;
        }
        let shown = shown?;
        let (opens, closes) = shown.split_once(CALL)?;
        if closes.contains(CALL) {
            return None;
        }
        edits.retain(|edit| !converted(edit));
        let closes = format!("{closes}{note}");
        for (from, to, new) in [(start, call, opens), (after, end, closes.as_str())] {
            edits.push(LineEdit {
                start: from,
                end: to,
                text: new.to_owned(),
                kind: "field",
                was: text[from..to].to_owned(),
            });
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
        Some(())
    }
}

/// Whether the prototype `value` is one the debug information of this build
/// or a user states.
fn stated_type(set: &AnnotationSet, value: &Value) -> bool {
    matches!(
        store::provenance(set, value),
        store::DECLARED | store::DEBUG_INFO
    )
}

#[cfg(test)]
mod tests {
    use super::super::tests::{entry, flagged_texts, set, shown_lines};
    use super::*;

    /// The type of `(int64_t)scale(d)` is in a user's prototype, and not in
    /// one of another tool's, nor of a debug file the set has no record of.
    #[test]
    fn a_result_is_stated_by_a_user_and_not_by_a_guess() {
        let set = set();
        let (name, sig) = c::parse_prototype(
            "double scale(double d)",
            &Abi::SYSV_X86_64,
            &store::SetResolver::new(&set),
        )
        .unwrap();
        let from = |source| stated_type(&set, &store::signature_to_json(Some(&name), &sig, source));
        assert!(from(store::DECLARED));
        assert!(!from(store::IMPORTED));
        assert!(!from(store::DEBUG_INFO));
    }

    /// `f(x)->state = 5;` is `mov dword [rax+4], 5` after `call f`: a load
    /// or store of the bytes of one member through what `f` returns is that
    /// member, with the call and its arguments where they were. Bytes of
    /// more than one member, behind the class, or of another width than the
    /// member's keep the address, and so does the result of a function
    /// merged with one that returns something else.
    #[test]
    fn a_member_through_a_calls_result_is_named() {
        let texts = [
            "uint64_t sub_2000(uint64_t rdi) {",
            "    *(uint32_t*)((uint64_t)sub_3000(rdi) + 4) = 5;",
            "    v1 = *(uint64_t*)((uint64_t)sub_3000(rdi) + 0x20);",
            "    v2 = *(uint32_t*)sub_3000(rdi);",
            "    v4 = *(uint64_t*)sub_3000(rdi);",
            "    v5 = *(uint32_t*)((uint64_t)sub_3000(rdi) + 0x24);",
            "    v6 = *(uint32_t*)((uint64_t)sub_3000(rdi) + 0x2c);",
            "    v7 = *(uint32_t*)((uint64_t)sub_5000(rdi) + 4);",
            "    return v1;",
            "}",
        ];
        let prototypes = [
            ("0x2000", "long run(unsigned long k)"),
            ("0x3000", "struct conn *find(unsigned long k)"),
        ];
        let shown = |flags: &[(&str, &str)]| {
            flagged_texts(
                Abi::SYSV_X86_64,
                &prototypes,
                flags,
                0x2000,
                &[],
                &texts,
                None,
            )
        };
        let has = |shown: &[String], part: &str| {
            assert!(
                shown.iter().any(|line| line.contains(part)),
                "{part} in {shown:#?}"
            );
        };
        let lines = shown(&[]);
        let mut set = set();
        let (name, mut sig) = c::parse_prototype(
            "struct conn *at(unsigned long k)",
            &Abi::SYSV_X86_64,
            &store::SetResolver::new(&set),
        )
        .unwrap();
        if let Some(Ty::Pointer { reference, .. }) = &mut sig.ret {
            *reference = true;
        }
        set.insert_for_tests(
            store::SIGNATURE,
            "0x4000",
            entry(store::signature_to_json(Some(&name), &sig, store::DECLARED)),
        );
        let by_reference = shown_lines(
            &set,
            &["    v1 = *(uint32_t*)((uint64_t)sub_4000(v2) + 4);"],
        );
        has(&by_reference, "at(v2).state;");
        has(&lines, "    find(k)->state = 5;");
        has(&lines, "find(k)->total;");
        has(&lines, "find(k)->fd;");
        has(&lines, "v4 = *(uint64_t*)");
        has(&lines, "find(k) + 0x24);");
        has(&lines, "find(k) + 0x2c);");
        has(&lines, "sub_5000(k) + 4);");
        // The calls stay as many as they were.
        assert_eq!(
            lines.iter().filter(|line| line.contains("find(k)")).count(),
            6
        );
        let folded = shown(&[("0x3000", "folded_return_differs")]);
        assert!(
            !folded.iter().any(|line| line.contains(")->")),
            "{folded:#?}"
        );
    }
}
