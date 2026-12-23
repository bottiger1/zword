//! What a function does that no compiler decides, to tell of a change
//! whether a third build has it already.
//!
//! Two builds of one source by two compilers differ in nearly every
//! instruction. What the source names stays: the functions it calls, by
//! name, its texts, the constants and limits it computes and compares with,
//! the data it uses and what that data holds. A [`Facts`] is that of one
//! function with the parts the compiler split off it; [`compare`] says of
//! what two builds differ in whether the third is as the one or the other.
//!
//! The answer is `already_there` only where everything read of the function
//! is the same in the third build as in the one with the change. The numbers
//! and the member offsets, which a compiler may write otherwise, count too:
//! where they differ the answer is that it is not known, and so does what
//! follows what: which call comes behind a call and on each side of a branch.
//! Not read are which values go into a call, a comparison or a sum.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
    sync::Arc,
};

use iced_x86::{ConditionCode, FlowControl, Instruction, Mnemonic, OpKind, Register};
use serde_json::{Value, json};

use super::{
    clip_to,
    features::{Features, RefKind, Reference},
    matcher::{Resolver, Target, name_hash},
    shifts::{self, hex, immediate_bits, instructions, is_stack, signed_immediate},
    weak::whole,
};
use crate::{
    function_index::{Containing, FunctionIndex, NameKind},
    image::Image,
    tables::{Data, Kind as Pointed, Pointer, Word},
};

/// Facts listed in one part of an answer.
const MAX_LISTED: usize = 12;
/// Bytes of a text that an answer prints.
const MAX_TEXT: usize = 120;
/// Bytes of one object whose contents are read.
const MAX_CONTENTS: u64 = 256 * 1024;
/// Functions that one function's own code is read from.
const MAX_PARTS: usize = 64;
const UNNAMED_CALL: &str = "a call of a function without a name";
const UNREAD_CODE: &str = "code that could not be read";
const UNREAD_JUMP: &str = "a jump to code that is no function";
const UNREAD_PARTS: &str = "more parts than are read";
const UNREAD_TEXT: &str = "a text that could not be read";
const UNREAD_CONTENTS: &str = "the contents of named data";
const UNNAMED_DATA: &str = "data without a name";
const UNNAMED_POINTER: &str = "a pointer without a name";
/// Instructions after a comparison in which its use is looked for.
const FLAG_WINDOW: usize = 8;
/// Instructions passed over to the next call or branch.
const MAX_EVENT_STEPS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// A function called, by name.
    Call,
    /// A call through a table of functions, by its slot.
    Slot,
    Text,
    /// A name whose address or value is used: data, or a function that is
    /// not called there.
    Data,
    /// What the file has in the named data.
    Contents,
    /// A number the code loads from read-only data.
    Constant,
    /// Where a comparison with a number divides.
    Limit,
    /// The bits a test or a shift takes.
    Bits,
    /// How often something is compared with zero.
    Zero,
    /// A subtraction, product, quotient or sum of numbers with a point.
    Arithmetic,
    /// Any other number in an instruction.
    Number,
    /// An offset from a register that is not the stack's.
    Member,
    /// What comes behind a call or on the two sides of a branch.
    Order,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::Slot => "virtual_call_slot",
            Self::Text => "text",
            Self::Data => "uses",
            Self::Contents => "contents_of",
            Self::Constant => "constant",
            Self::Limit => "limit",
            Self::Bits => "bits",
            Self::Zero => "test_for_zero",
            Self::Arithmetic => "arithmetic",
            Self::Number => "number",
            Self::Member => "member_offset",
            Self::Order => "order",
        }
    }

    /// Whether a difference of this kind is a change to name. The others
    /// are often the compiler's: they only keep an answer from being given.
    fn is_said(self) -> bool {
        !matches!(
            self,
            Self::Bits | Self::Arithmetic | Self::Zero | Self::Number | Self::Member | Self::Order
        )
    }
}

/// A fact's label, and what tells it from others of the same label.
type Fact = (Kind, String, u64);

/// How often each fact holds in one function, and why what was read is not
/// all of it.
#[derive(Debug, Default)]
pub(super) struct Facts {
    counts: BTreeMap<Fact, usize>,
    /// The named data whose contents were read: by name, where it lies and a
    /// key of what it holds.
    objects: BTreeMap<String, BTreeSet<(u64, u64, u64)>>,
    /// The names in [`Kind::Data`] that are those of functions of the build.
    functions: BTreeSet<String>,
    unread: BTreeSet<&'static str>,
}

impl Facts {
    fn add(&mut self, kind: Kind, label: impl Into<String>, own: u64) {
        *self.counts.entry((kind, label.into(), own)).or_default() += 1;
    }

    /// Whether contents of the data `label` names were read.
    fn holds(&self, label: &str) -> bool {
        self.counts
            .keys()
            .any(|fact| fact.0 == Kind::Contents && fact.1 == label)
    }

    fn count(&self, fact: &Fact) -> usize {
        self.counts.get(fact).copied().unwrap_or(0)
    }
}

/// One build, for its functions' facts.
pub(super) struct Build<'a> {
    pub index: &'a FunctionIndex,
    pub features: &'a Features,
    pub image: Arc<Image>,
    pub data: Data,
    resolver: Resolver<'a>,
    /// Where the image has its named data.
    places: HashMap<&'a str, u64>,
    /// What [`Self::uses`] calls the functions without a name that have a
    /// pair.
    pub nameless: HashMap<u32, String>,
    contents: RefCell<HashMap<u64, Option<u64>>>,
}

/// The name a called function is listed by: the two or three functions
/// that a compiler makes of one constructor or destructor have one, for
/// which of them is called is the compiler's choice.
fn callee_label(symbol: &str) -> String {
    let symbol = whole(symbol);
    if symbol.starts_with("_ZN") {
        for (other, one) in [("C2E", "C1E"), ("D2Ev", "D1Ev")] {
            if let Some(at) = symbol.rfind(other)
                && (other == "C2E" || at + other.len() == symbol.len())
            {
                return format!("{}{one}{}", &symbol[..at], &symbol[at + other.len()..]);
            }
        }
    }
    symbol.to_owned()
}

impl<'a> Build<'a> {
    pub fn new(
        index: &'a FunctionIndex,
        features: &'a Features,
        image: Arc<Image>,
        data: Data,
        other: (&Features, &FunctionIndex),
    ) -> Self {
        let mut places = HashMap::new();
        for ordinal in 0..index.name_count() {
            let name = index.name(ordinal);
            if name.kind == NameKind::Data && data.one_place(name.name) {
                places.entry(name.name).or_insert(name.address);
            }
        }
        Self {
            index,
            features,
            image,
            data,
            places,
            resolver: Resolver::new(features, index, other.0, other.1),
            nameless: HashMap::new(),
            contents: RefCell::default(),
        }
    }

    /// The name of the function at `ordinal`, without what a compiler adds.
    pub fn name(&self, ordinal: u32) -> Option<&'a str> {
        self.resolver.function_name(ordinal as usize).map(whole)
    }

    pub fn facts(&self, ordinal: u32) -> Facts {
        self.read(ordinal, true)
    }

    /// The facts that need no look at the instructions: calls, texts, named
    /// data, constants loaded from read-only data.
    pub fn uses(&self, ordinal: u32) -> Facts {
        self.read(ordinal, false)
    }

    fn read(&self, ordinal: u32, operands: bool) -> Facts {
        let mut facts = Facts::default();
        let own = self.name(ordinal);
        let mut code = vec![ordinal];
        let mut at = 0;
        while let Some(&part) = code.get(at) {
            at += 1;
            let function = &self.features.functions[part as usize];
            if operands {
                let Some(listing) = instructions(&self.image, self.features, part, 64) else {
                    facts.unread.insert(UNREAD_CODE);
                    continue;
                };
                if listing
                    .last()
                    .is_none_or(|last| last.next_ip() < function.end)
                {
                    facts.unread.insert(UNREAD_CODE);
                }
                self.operands(&listing, &mut facts);
                self.order(&listing, own, &mut facts);
            }
            for reference in self.features.references_of(function) {
                let target =
                    self.resolver
                        .target(reference.kind, reference.target, reference.width);
                let kind = if reference.kind.is_transfer() {
                    Kind::Call
                } else {
                    Kind::Data
                };
                match target {
                    Target::Function(callee) => {
                        let name = self.name(callee);
                        // A part of this function's own code: `f.part.0`.
                        if name.is_some() && name == own && callee != ordinal {
                            if !code.contains(&callee) {
                                if code.len() < MAX_PARTS {
                                    code.push(callee);
                                } else {
                                    facts.unread.insert(UNREAD_PARTS);
                                }
                            }
                            continue;
                        }
                        match name {
                            Some(name) => {
                                let label = callee_label(name);
                                if kind == Kind::Data {
                                    facts.functions.insert(label.clone());
                                }
                                facts.add(kind, label, 0);
                            }
                            None if callee == ordinal => facts.add(kind, "itself", 0),
                            None if !operands && self.nameless.contains_key(&callee) => {
                                facts.add(kind, self.nameless[&callee].as_str(), 0);
                            }
                            None => _ = facts.unread.insert(UNNAMED_CALL),
                        }
                    }
                    Target::Import(name) => match self.places.get(name) {
                        // The image's own data, through a slot.
                        Some(place) if !reference.kind.is_transfer() => {
                            let own = Reference {
                                target: *place,
                                width: 0,
                                ..*reference
                            };
                            self.data(&own, &mut facts);
                        }
                        _ => facts.add(kind, callee_label(name), 0),
                    },
                    Target::Indirect(_, resolver) => match self.name(resolver) {
                        Some(name) => facts.add(kind, callee_label(name), 0),
                        None => _ = facts.unread.insert(UNNAMED_CALL),
                    },
                    Target::String(_) => self.text(reference.target, &mut facts),
                    Target::Other if reference.kind.is_transfer() => {
                        // From one part of the function into another.
                        let inside = (function.address..function.end).contains(&reference.target)
                            || match self.index.containing(reference.target) {
                                Containing::Inside(other) => {
                                    code.contains(&(other.ordinal as u32))
                                        || own.is_some() && self.name(other.ordinal as u32) == own
                                }
                                _ => false,
                            };
                        if !inside {
                            facts.unread.insert(UNREAD_JUMP);
                        }
                    }
                    Target::Other => self.data(reference, &mut facts),
                }
            }
        }
        facts
    }

    fn text(&self, address: u64, facts: &mut Facts) {
        match self.data.text(address) {
            Some(text) => {
                // Where the compiler found a source file is not the source's.
                let text = match source_file(&text) {
                    Some(file) => file.to_owned(),
                    None => text,
                };
                let label = clip_to(&text, MAX_TEXT);
                facts.add(Kind::Text, label, name_hash(&text));
            }
            None => _ = facts.unread.insert(UNREAD_TEXT),
        }
    }

    fn data(&self, reference: &Reference, facts: &mut Facts) {
        let (address, width) = (reference.target, u64::from(reference.width));
        let place = self.features.place_at(address, reference.access());
        if place.is_some_and(|place| place.jump_table) {
            return;
        }
        if place.is_some_and(|place| place.text && !place.writable) {
            return self.text(address, facts);
        }
        if let Some((name, offset)) = self.data.name_of(address) {
            let name = whole(name);
            // A compiler may add the offset of a table of virtual functions
            // to its address in the code.
            let label = if offset == 0 || name.starts_with("_ZTV") {
                name.to_owned()
            } else {
                format!("{name}+{offset:#x}")
            };
            facts.add(Kind::Data, label, 0);
            // What a program fills when it runs has no contents in the file.
            if let Some(object) = self.data.object_at(address)
                && self.data.in_this_file(object.start)
            {
                match self.contents(object.clone()) {
                    Some(contents) => {
                        facts.add(Kind::Contents, name, contents);
                        facts.objects.entry(name.to_owned()).or_default().insert((
                            object.start,
                            object.end,
                            contents,
                        ));
                    }
                    None => _ = facts.unread.insert(UNREAD_CONTENTS),
                }
            }
            return;
        }
        if place.is_some_and(|place| !place.writable)
            && self.data.is_data(address)
            && (1..=64).contains(&width)
        {
            if self.holds_pointer(address, width) {
                facts.unread.insert(UNNAMED_POINTER);
                return;
            }
            let value = self.image.read_mapped_bytes(address, width as usize);
            let Ok(bytes) = value else {
                facts.unread.insert("a constant that could not be read");
                return;
            };
            facts.add(Kind::Constant, constant(&bytes.bytes), 0);
            return;
        }
        facts.unread.insert(UNNAMED_DATA);
    }

    /// Whether the loader writes an address in the bytes, or they cannot be
    /// read as words.
    fn holds_pointer(&self, address: u64, width: u64) -> bool {
        let end = (address + width).next_multiple_of(8);
        self.data
            .words(address & !7..end)
            .is_none_or(|words| words.iter().any(|word| word.pointer.is_some()))
    }

    /// What comes behind each call and on the two sides of each branch.
    fn order(&self, code: &[Instruction], own: Option<&str>, facts: &mut Facts) {
        for (at, one) in code.iter().enumerate() {
            match one.flow_control() {
                FlowControl::Call | FlowControl::IndirectCall => {
                    let (this, next) = (self.event(code, at, own), self.event(code, at + 1, own));
                    facts.add(Kind::Order, format!("{this}, {next}"), 0);
                }
                FlowControl::ConditionalBranch => {
                    let taken = match place_of(code, one.near_branch_target()) {
                        Some(target) => self.event(code, target, own),
                        None => self.jump(one, own),
                    };
                    let next = self.event(code, at + 1, own);
                    // `x < 4` and the test of the opposite are one.
                    let (first, second) = match one.condition_code() {
                        ConditionCode::ne
                        | ConditionCode::ge
                        | ConditionCode::g
                        | ConditionCode::ae
                        | ConditionCode::a
                        | ConditionCode::ns
                        | ConditionCode::np
                        | ConditionCode::no => (next, taken),
                        _ => (taken, next),
                    };
                    let label = match compared(code, at) {
                        Some((value, _)) => {
                            let limit = limits(value, std::slice::from_ref(one));
                            limit.into_iter().collect::<String>()
                        }
                        // Of two variables either may stand first.
                        None => {
                            let mut sides = [first, second];
                            sides.sort();
                            facts.add(Kind::Order, format!("if: {} | {}", sides[0], sides[1]), 0);
                            continue;
                        }
                    };
                    facts.add(Kind::Order, format!("if {label}: {first} | {second}"), 0);
                }
                _ => {}
            }
        }
    }

    /// The first call, branch or return from the instruction at `at` on.
    fn event(&self, code: &[Instruction], mut at: usize, own: Option<&str>) -> String {
        for _ in 0..MAX_EVENT_STEPS {
            let Some(one) = code.get(at) else {
                return "end".to_owned();
            };
            match one.flow_control() {
                FlowControl::Next => at += 1,
                FlowControl::UnconditionalBranch => {
                    match place_of(code, one.near_branch_target()) {
                        Some(target) => at = target,
                        None => return self.jump(one, own),
                    }
                }
                FlowControl::ConditionalBranch => return "branch".to_owned(),
                FlowControl::Return => return "return".to_owned(),
                FlowControl::Call => return self.jump(one, own),
                FlowControl::IndirectCall | FlowControl::IndirectBranch => {
                    if !one.is_ip_rel_memory_operand() {
                        return "indirect call".to_owned();
                    }
                    let slot = one.ip_rel_memory_address();
                    return self.goes_to(RefKind::SlotCall, slot, own);
                }
                _ => return "stop".to_owned(),
            }
        }
        "code".to_owned()
    }

    /// Where a direct call, or a jump out of the listing, goes to.
    fn jump(&self, one: &Instruction, own: Option<&str>) -> String {
        self.goes_to(RefKind::Call, one.near_branch_target(), own)
    }

    fn goes_to(&self, kind: RefKind, target: u64, own: Option<&str>) -> String {
        let name = match self.resolver.target(kind, target, 0) {
            Target::Function(callee) | Target::Indirect(_, callee) => self.name(callee),
            Target::Import(name) => Some(name),
            _ => None,
        };
        match name {
            Some(name) if Some(name) == own => "itself".to_owned(),
            Some(name) => callee_label(name),
            None => "code".to_owned(),
        }
    }

    /// A key of what the file has in an object: its bytes, and what its
    /// pointers go to by name or as text.
    fn contents(&self, object: Range<u64>) -> Option<u64> {
        if let Some(known) = self.contents.borrow().get(&object.start) {
            return *known;
        }
        let key = self.read_contents(object.clone());
        self.contents.borrow_mut().insert(object.start, key);
        key
    }

    fn read_contents(&self, object: Range<u64>) -> Option<u64> {
        let length = object.end.checked_sub(object.start)?;
        if length > MAX_CONTENTS {
            return None;
        }
        let mut key = format!("{length:#x}");
        if !object.start.is_multiple_of(8) || !length.is_multiple_of(8) {
            // Too small or not placed for pointers.
            let around = object.start & !7..object.end.checked_next_multiple_of(8)?;
            if self
                .data
                .words(around)?
                .iter()
                .any(|word| word.pointer.is_some())
            {
                return None;
            }
            let bytes = self
                .image
                .read_mapped_bytes(object.start, length as usize)
                .ok()?;
            for byte in bytes.bytes {
                key.push_str(&format!("{byte:02x}"));
            }
            return Some(name_hash(&key));
        }
        for word in self.data.words(object)? {
            key.push('|');
            key.push_str(&self.word(&word)?);
        }
        Some(name_hash(&key))
    }

    fn word(&self, word: &Word) -> Option<String> {
        let Some(pointer) = &word.pointer else {
            return Some(format!("{:x}", u64::from_le_bytes(word.bytes)));
        };
        let target = match pointer {
            Pointer::Import(name, _) if name.is_empty() => return None,
            Pointer::Import(name, 0) => return Some(format!("&{}", whole(name))),
            Pointer::Import(name, addend) => return Some(format!("&{}+{addend:x}", whole(name))),
            Pointer::To(target) => *target,
        };
        if matches!(self.data.kind(pointer), Pointed::Text | Pointed::ShortText) {
            return self.data.text(target).map(|text| format!("{text:?}"));
        }
        if let Some(function) = self.index.at_entry(target) {
            let ordinal = function.ordinal;
            let name = self
                .resolver
                .thunk(ordinal)
                .or_else(|| self.name(ordinal as u32))?;
            return Some(format!("&{}", whole(name)));
        }
        match self.data.name_of(target)? {
            (name, 0) => Some(format!("&{}", whole(name))),
            (name, offset) => Some(format!("&{}+{offset:x}", whole(name))),
        }
    }

    /// The numbers in the instructions of `code`.
    fn operands(&self, code: &[Instruction], facts: &mut Facts) {
        for (at, one) in code.iter().enumerate() {
            for operand in 0..one.op_count() {
                if one.op_kind(operand) != OpKind::Memory {
                    continue;
                }
                let base = one.memory_base();
                if one.is_ip_rel_memory_operand() || base == Register::None || is_stack(base) {
                    continue;
                }
                let displacement = one.memory_displacement64() as i64;
                if matches!(
                    one.flow_control(),
                    FlowControl::IndirectCall | FlowControl::IndirectBranch
                ) || shifts::loads_callee(code, at)
                {
                    facts.add(Kind::Slot, hex(displacement), 0);
                } else if displacement != 0 && one.mnemonic() != Mnemonic::Nop {
                    facts.add(Kind::Member, hex(displacement), 0);
                }
            }
            if let Some(value) = comparison(one) {
                for limit in limits(value, &code[at + 1..]) {
                    if limit == "== 0x0" {
                        facts.add(Kind::Zero, "", 0);
                    } else {
                        facts.add(Kind::Limit, limit, 0);
                    }
                }
                continue;
            }
            if is_arithmetic(one) {
                facts.add(
                    Kind::Arithmetic,
                    format!("{:?}", one.mnemonic()).to_lowercase(),
                    0,
                );
            }
            let number = (0..one.op_count())
                .find_map(|operand| Some((operand, immediate_bits(one.op_kind(operand))?)));
            let Some((operand, bits)) = number else {
                continue;
            };
            let value = signed_immediate(one, operand, bits);
            match one.mnemonic() {
                Mnemonic::Test
                | Mnemonic::And
                | Mnemonic::Or
                | Mnemonic::Xor
                | Mnemonic::Bt
                | Mnemonic::Bts
                | Mnemonic::Btr
                | Mnemonic::Btc
                | Mnemonic::Shl
                | Mnemonic::Shr
                | Mnemonic::Sar
                    if !stack_operand(one) =>
                {
                    facts.add(
                        Kind::Bits,
                        format!("{:?} {}", one.mnemonic(), hex(value)).to_lowercase(),
                        0,
                    );
                }
                _ if value == 0 || stack_operand(one) => {}
                _ => facts.add(Kind::Number, hex(value), 0),
            }
        }
    }
}

/// The name of a source file that `text` is the path of.
fn source_file(text: &str) -> Option<&str> {
    const ENDS: [&str; 8] = [".h", ".hpp", ".hh", ".inl", ".c", ".cc", ".cpp", ".cxx"];
    let (_, file) = text.rsplit_once(['/', '\\'])?;
    let path = !text.contains([' ', '%', '\n']) && ENDS.iter().any(|end| file.ends_with(end));
    path.then_some(file)
}

/// The place of the instruction at `address` in a listing.
fn place_of(code: &[Instruction], address: u64) -> Option<usize> {
    code.binary_search_by_key(&address, |one| one.ip()).ok()
}

/// The number that the flags a branch reads were set by a comparison with,
/// and where that is. `None` for flags of anything else.
fn compared(code: &[Instruction], branch: usize) -> Option<(i64, usize)> {
    for at in (branch.saturating_sub(FLAG_WINDOW)..branch).rev() {
        let one = &code[at];
        if one.rflags_modified() == 0 {
            continue;
        }
        return comparison(one).map(|value| (value, at));
    }
    None
}

/// The number an instruction compares with: that of a `cmp`, and zero for a
/// `test` of a register with itself.
fn comparison(one: &Instruction) -> Option<i64> {
    match one.mnemonic() {
        Mnemonic::Cmp => (0..one.op_count()).find_map(|operand| {
            let bits = immediate_bits(one.op_kind(operand))?;
            Some(signed_immediate(one, operand, bits))
        }),
        Mnemonic::Test => (one.op0_kind() == OpKind::Register
            && one.op1_kind() == OpKind::Register
            && one.op0_register() == one.op1_register())
        .then_some(0),
        _ => None,
    }
}

/// Whether an instruction does arithmetic that a compiler does not trade for
/// another: a sum of two integers may be an address computed.
fn is_arithmetic(one: &Instruction) -> bool {
    use Mnemonic::*;
    match one.mnemonic() {
        Sub => one.op1_kind() == OpKind::Register || one.op1_kind() == OpKind::Memory,
        Imul | Mul | Idiv | Div | Neg | Not | Addss | Addsd | Addps | Addpd | Subss | Subsd
        | Subps | Subpd | Mulss | Mulsd | Mulps | Mulpd | Divss | Divsd | Divps | Divpd | Minss
        | Minsd | Maxss | Maxsd | Sqrtss | Sqrtsd | Rcpss | Rsqrtss | Comiss | Comisd | Ucomiss
        | Ucomisd | Cvtsi2ss | Cvtsi2sd | Cvttss2si | Cvttsd2si | Cvtss2sd | Cvtsd2ss => true,
        _ => false,
    }
}

/// Whether an instruction moves the stack pointer.
fn stack_operand(one: &Instruction) -> bool {
    one.op0_kind() == OpKind::Register && one.op0_register().full_register() == Register::RSP
}

/// Where a comparison with `value` divides, by each use of its flags in the
/// instructions behind it: `x < 4` and `x <= 3` divide at the same place,
/// and so does the test of the opposite.
fn limits(value: i64, behind: &[Instruction]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for one in behind.iter().take(FLAG_WINDOW) {
        let between =
            |low: i64, sort: &str| format!("{sort}{} | {}", hex(low), hex(low.wrapping_add(1)));
        match one.condition_code() {
            ConditionCode::None => {}
            ConditionCode::e | ConditionCode::ne => _ = out.insert(format!("== {}", hex(value))),
            ConditionCode::l | ConditionCode::ge | ConditionCode::s | ConditionCode::ns => {
                out.insert(between(value.wrapping_sub(1), ""));
            }
            ConditionCode::le | ConditionCode::g => _ = out.insert(between(value, "")),
            ConditionCode::b | ConditionCode::ae => {
                out.insert(between(value.wrapping_sub(1), "unsigned "));
            }
            ConditionCode::be | ConditionCode::a => _ = out.insert(between(value, "unsigned ")),
            other => _ = out.insert(format!("{other:?} {}", hex(value))),
        }
        let ends = matches!(
            one.flow_control(),
            FlowControl::UnconditionalBranch
                | FlowControl::IndirectBranch
                | FlowControl::Return
                | FlowControl::Call
                | FlowControl::IndirectCall
        );
        if ends || one.rflags_modified() != 0 {
            break;
        }
    }
    out
}

/// Bytes that code loads as one number.
fn constant(bytes: &[u8]) -> String {
    let short = |text: String| (text.len() <= 12).then_some(text);
    let number = match bytes {
        [a, b, c, d] => short(format!("{:?}", f32::from_le_bytes([*a, *b, *c, *d])))
            .map(|text| format!("{text}f")),
        [a, b, c, d, e, f, g, h] => {
            let value = f64::from_le_bytes([*a, *b, *c, *d, *e, *f, *g, *h]);
            short(format!("{value:?}"))
        }
        _ => None,
    };
    let raw: String = bytes
        .iter()
        .rev()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    match number {
        Some(number) => format!("{number} (0x{raw})"),
        None => format!("0x{raw}"),
    }
}

/// One more or one less of something a function calls, says or uses, as an
/// answer prints it. The key tells two of one print apart.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Edit {
    pub text: String,
    key: u64,
}

/// The calls, texts and names of data that one function has more often than
/// the other; `None` where a call or a text of either is not known, or a
/// name that one of them lacks may be that of data which has no name in its
/// build. Other data without a name is not among them.
pub(super) fn edits(old: &Facts, new: &Facts) -> Option<Vec<Edit>> {
    let unread = |facts: &Facts| {
        [UNNAMED_CALL, UNREAD_JUMP, UNREAD_PARTS, UNREAD_TEXT]
            .iter()
            .any(|what| facts.unread.contains(what))
    };
    if unread(old) || unread(new) {
        return None;
    }
    let mut out = Vec::new();
    // Data without a name that `more` has beyond what `less` has: a number
    // read from it, or what [`Build::data`] could not say.
    let nameless = |more: &Facts, less: &Facts| {
        let count = |facts: &Facts, fact: &Fact| facts.counts.get(fact).copied().unwrap_or(0);
        more.unread.contains(UNNAMED_DATA)
            || more.unread.contains(UNNAMED_POINTER)
            || (more.counts.iter())
                .any(|(fact, held)| fact.0 == Kind::Constant && *held > count(less, fact))
    };
    let hidden = [nameless(old, new), nameless(new, old)];
    let named = |fact: &&Fact| matches!(fact.0, Kind::Call | Kind::Text | Kind::Data);
    let all: BTreeSet<&Fact> = old.counts.keys().chain(new.counts.keys()).collect();
    for fact in all.into_iter().filter(named) {
        let count = |facts: &Facts| facts.counts.get(fact).copied().unwrap_or(0);
        let sign = match count(new).cmp(&count(old)) {
            std::cmp::Ordering::Equal => continue,
            std::cmp::Ordering::Less => '-',
            std::cmp::Ordering::Greater => '+',
        };
        let is_function = [old, new]
            .iter()
            .any(|facts| facts.functions.contains(&fact.1));
        if fact.0 == Kind::Data && !is_function && hidden[usize::from(sign == '-')] {
            return None;
        }
        out.push(Edit {
            text: format!("{sign}{} {}", fact.0.name(), fact.1),
            key: fact.2,
        });
    }
    out.sort();
    Some(out)
}

/// Whether the symbol is that of a table of virtual functions, or of such
/// tables: the compiler lays them out, and what they hold changes with each
/// virtual function of the class.
fn is_virtual_table(name: &str) -> bool {
    ["_ZTV", "_ZTC", "_ZTT", "??_7", "??_8"]
        .iter()
        .any(|start| name.starts_with(start))
}

/// The named data both functions use that holds something else in the new
/// build's file.
#[derive(Debug, Default)]
pub(super) struct ChangedData {
    /// By name; virtual tables are not among them.
    pub rows: Vec<Value>,
    /// Whether either function uses data that was not compared.
    pub unread: bool,
}

/// `sides` are the old and the new build. Data the program can write is told
/// apart: only the two files are compared.
pub(super) fn changed_data(old: &Facts, new: &Facts, sides: [&Build<'_>; 2]) -> ChangedData {
    let mut out = ChangedData {
        unread: [old, new].iter().any(|facts| {
            [
                UNREAD_CODE,
                UNREAD_PARTS,
                UNREAD_CONTENTS,
                UNNAMED_DATA,
                UNNAMED_POINTER,
            ]
            .iter()
            .any(|what| facts.unread.contains(what))
        }),
        ..ChangedData::default()
    };
    for (name, olds) in &old.objects {
        let Some(news) = new.objects.get(name) else {
            continue;
        };
        let (Some(left), Some(right)) = (olds.first(), news.first()) else {
            continue;
        };
        if is_virtual_table(name) || olds == news {
            continue;
        }
        // A name of several objects says not which is which.
        if olds.len() != 1 || news.len() != 1 {
            out.unread = true;
            continue;
        }
        if left.2 == right.2 {
            continue;
        }
        let place = |side: &(u64, u64, u64)| json!({ "address": hex(side.0 as i64), "size": side.1 - side.0 });
        let writable = sides[0].data.writable(left.0) || sides[1].data.writable(right.0);
        out.rows.push(json!({
            "name": name,
            "status": if writable { "changed_in_file" } else { "changed" },
            "old": place(left),
            "new": place(right),
        }));
    }
    out
}

/// What a change is to the third build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    AlreadyThere,
    New,
    Partly,
    NotKnown,
}

impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Self::AlreadyThere => "already_there",
            Self::New => "new",
            Self::Partly => "partly",
            Self::NotKnown => "not_known",
        }
    }
}

/// The facts as text: `+` for what the build with the change has more of,
/// `-` for what it has less of, `~` for what holds something else in it.
fn listed(facts: &[(&Fact, bool)]) -> Value {
    let mut items: Vec<String> = Vec::new();
    for (fact, more) in facts {
        let (kind, label, _) = fact;
        let other = |(held, _): &(&Fact, bool)| {
            held.0 == Kind::Contents && held.1 == *label && *held != *fact
        };
        let sign = match more {
            _ if *kind == Kind::Contents && facts.iter().any(other) => '~',
            true => '+',
            false => '-',
        };
        let text = format!("{sign}{} {label}", kind.name());
        let text = text.trim_end().to_owned();
        if !items.contains(&text) {
            items.push(text);
        }
    }
    if items.len() > MAX_LISTED {
        let more = items.len() - MAX_LISTED;
        items.truncate(MAX_LISTED);
        items.push(format!("and {more} more"));
    }
    json!(items)
}

/// Whether the third build has what `changed` has and `base` has not, and
/// lacks what only `base` has. Facts are a selection of what a function
/// does, so they never prove it: `proof` says whether the third build's
/// function is proven to have the code of the changed one, or why not.
pub(super) fn compare(
    base: &Facts,
    changed: &Facts,
    third: &Facts,
    proof: &Result<(), String>,
) -> (Status, Value) {
    let (mut there, mut new) = (Vec::new(), Vec::new());
    let mut apart = Vec::new();
    let all: BTreeSet<&Fact> = base
        .counts
        .keys()
        .chain(changed.counts.keys())
        .chain(third.counts.keys())
        .collect();
    for fact in all {
        let counts = (base.count(fact), changed.count(fact), third.count(fact));
        if counts.1 != counts.2 {
            apart.push((fact, counts.1 > counts.2));
        }
        if counts.0 == counts.1 || !fact.0.is_said() {
            continue;
        }
        // One of the two uses the name and has nothing in its file for it:
        // the data of another module.
        if fact.0 == Kind::Contents && !(base.holds(&fact.1) && changed.holds(&fact.1)) {
            let used = |facts: &Facts| {
                facts
                    .counts
                    .keys()
                    .any(|key| key.0 == Kind::Data && key.1.starts_with(&fact.1))
            };
            if used(base) && used(changed) {
                continue;
            }
        }
        let more = counts.1 > counts.0;
        let has = if more {
            counts.2 >= counts.1
        } else {
            counts.2 <= counts.1
        };
        if has { &mut there } else { &mut new }.push((fact, more));
    }
    let unread: BTreeSet<&str> = [base, changed, third]
        .iter()
        .flat_map(|facts| facts.unread.iter().copied())
        .collect();
    let mut value = json!({});
    if !unread.is_empty() {
        value["not_read"] = json!(unread);
    }
    // What was not read may be what a list says is not there.
    let hidden = unread.contains(UNNAMED_CALL) || unread.contains(UNREAD_CODE);
    // The proof is of the code, of what it calls by the pairs of the two
    // builds, and of read-only data.
    let proven =
        proof.is_ok() && apart.is_empty() && unread.iter().all(|what| *what == UNNAMED_CALL);
    let status = if proven {
        value.as_object_mut().map(|value| value.remove("not_read"));
        Status::AlreadyThere
    } else if there.is_empty() && new.is_empty() {
        value["why"] = json!("nothing of the kinds compared differs between the two builds");
        Status::NotKnown
    } else if hidden {
        Status::NotKnown
    } else if there.is_empty() {
        Status::New
    } else if !new.is_empty() {
        Status::Partly
    } else if !unread.is_empty() {
        Status::NotKnown
    } else if !apart.is_empty() {
        value["why"] = json!(
            "the third build has all that is listed, but its function still differs from the one with the change"
        );
        value["still_differs"] = listed(&apart);
        Status::NotKnown
    } else {
        Status::Partly
    };
    if let Err(why) = proof
        && status != Status::New
    {
        value["unproven"] = json!(why);
    }
    value["status"] = json!(status.name());
    if !there.is_empty() {
        value["already_there"] = listed(&there);
    }
    if !new.is_empty() {
        value["new"] = listed(&new);
    }
    (status, value)
}
