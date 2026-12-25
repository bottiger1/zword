//! Names for constant addresses (semantic profiles with `PassSet::NAMES`,
//! docs/pseudocode-semantics.md "Names for addresses").
//!
//! The constant-literal rules (`super::literals`) print a constant the code
//! reads as a pointer as the string, data symbol or function start the
//! image has there. This layer adds what the image says of an address none
//! of those name:
//!
//! - an import thunk (a stub whose one instruction jumps through a named
//!   import slot) prints as the import's name, with the thunk's address in
//!   a comment: `g_140035378 = (uint64_t)DebugBreak /* 0x140004ca0, import
//!   thunk */;`;
//! - code whose first instruction is an indirect-branch landing (x86
//!   `endbr64`/`endbr32`, AArch64 `bti c`/`bti jc`) prints as
//!   `sub_<address>`, commented as an inferred function start;
//! - a Mach-O constant `CFString` (`__cfstring`: a class reference bound to
//!   `___CFConstantStringClassReference`, the 8-bit flags `0x7c8`, a
//!   pointer to its characters and their count) prints as `CFSTR("...")`;
//! - a string a library function takes that reads it up to its NUL
//!   ([`READ_TO_NUL`]), which the constant-literal rules leave as an address
//!   because so short a run of `.rodata` bytes (one character, or none), or
//!   one no other string ends before, may be anything, prints as its literal;
//! - any other address of a mapped section that is not executable prints as
//!   `&g_<address>`: the object there, whose type the text does not know;
//!   one the text only reads or writes through does so there,
//!   `*(uint128_t *)&g_<address>`, and stays a constant to the other rules.
//!
//! The layer names only a constant the instructions compute (a PC-relative
//! address, an `adrp`+`add` pair), never one an instruction holds as a 32-bit
//! immediate: in an image loaded at address zero (an ELF executable built as
//! position independent) sizes and flags look like addresses.
//!
//! What is observed and what is inferred: the thunk's decoded jump and the
//! import it names, the landing instruction's bytes, the `CFString`'s words
//! and characters, the prototype's parameter type and the section's flags
//! are read from the image; that the constant is used as a pointer to them
//! is inferred from its uses, as for every constant literal (basis
//! `assumed`). An inferred function start says so in its comment.

use std::collections::{HashMap, HashSet};

use super::calls::{ArgPlace, CallTable, Callee, CalleeSource, Source};
use super::hir::{Class, Function, Op, Pred, Target, ValueId};
use super::literals::{Shape, Shown, StringWindow, Uses};
use super::protos;

/// Bytes of the code scanned for landing instructions per image.
const MAX_LANDING_SCAN_BYTES: u64 = 256 * 1024 * 1024;
/// Constant `CFString`s read per image.
const MAX_CF_STRINGS: usize = 1 << 18;
/// Characters of a `CFString` read.
const MAX_CF_CHARACTERS: u64 = 4096;
/// Bytes read for a string a prototype takes.
const GIVEN_STRING_BYTES: usize = super::literals::BESIDE_BYTES;
/// The library functions that read each `char *` they are given up to its NUL
/// and no further, and do not keep it. Not those that take a count beside it.
const READ_TO_NUL: &[&str] = &[
    "GetModuleHandleA",
    "GetProcAddress",
    "LoadLibraryA",
    "LoadLibraryExA",
    "MessageBoxA",
    "OutputDebugStringA",
    "_access",
    "_atoi64",
    "_mkdir",
    "_open",
    "_popen",
    "_rmdir",
    "_strcmpi",
    "_strdup",
    "_stricmp",
    "_stricoll",
    "_strtoi64",
    "_strtoui64",
    "_unlink",
    "access",
    "atof",
    "atoi",
    "atol",
    "atoll",
    "dlopen",
    "dlsym",
    "fopen",
    "fopen64",
    "fopen_s",
    "fprintf",
    "fputs",
    "freopen",
    "freopen64",
    "getenv",
    "lstrcatA",
    "lstrcmpA",
    "lstrcmpiA",
    "lstrcpyA",
    "lstrlenA",
    "mkdir",
    "open",
    "open64",
    "opendir",
    "perror",
    "popen",
    "printf",
    "puts",
    "remove",
    "rename",
    "rmdir",
    "setenv",
    "setlocale",
    "sprintf",
    "sscanf",
    "stat",
    "stat64",
    "strcasecmp",
    "strcasestr",
    "strcat",
    "strcat_s",
    "strchr",
    "strchrnul",
    "strcmp",
    "strcmpi",
    "strcoll",
    "strcpy",
    "strcpy_s",
    "strcspn",
    "strdup",
    "stricmp",
    "strlen",
    "strpbrk",
    "strrchr",
    "strspn",
    "strstr",
    "strtod",
    "strtof",
    "strtok",
    "strtok_r",
    "strtok_s",
    "strtol",
    "strtold",
    "strtoll",
    "strtoul",
    "strtoull",
    "system",
    "unlink",
    "unsetenv",
    "vfprintf",
    "vprintf",
    "vsprintf",
];
/// Values a short string is followed through.
const MAX_GIVEN: usize = 32;

/// What the image holds at an address (`CalleeSource::address_name`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddressName {
    /// A stub that jumps through the slot of this import (observed decode).
    ImportThunk(String),
    /// Code whose first instruction is an indirect-branch landing.
    Landing,
    /// A constant `CFString` of these 8-bit characters.
    CfString(Vec<u8>),
    /// An address of a mapped section that is not executable.
    Data,
    /// An address of a code section where a compiler starts functions (a
    /// multiple of 16), in an image whose loader moves it.
    Code,
}

/// The image facts the layer reads, made once per image.
#[derive(Debug, Default)]
pub struct AddressBook {
    /// `[start, end)` of the mapped sections that are not executable,
    /// ascending.
    data: Vec<(u64, u64)>,
    /// Addresses of landing instructions in executable sections, ascending.
    landings: Vec<u64>,
    /// Constant `CFString`s by address.
    cf_strings: HashMap<u64, Vec<u8>>,
    /// `[start, end)` of the sections that hold code, ascending, of an
    /// image the loader moves.
    pub(crate) code: Vec<(u64, u64)>,
    /// Whether every executable byte was scanned for landings.
    pub landings_complete: bool,
}

impl AddressBook {
    /// The book of an image: its segments (or PE sections) as the loader
    /// maps them, its Mach-O `__cfstring` sections, and the Mach-O sections
    /// of no instructions in executable segments (`__TEXT,__const`),
    /// `[start, end)`.
    pub fn build(
        image: &crate::image::Image,
        cf_string_sections: &[(u64, u64)],
        data_sections: &[(u64, u64)],
    ) -> Self {
        let mut book = AddressBook::default();
        for segment in &image.info.segments {
            if segment.memory_size == 0 || segment.executable || !segment.readable {
                continue;
            }
            if let Some(end) = segment.address.checked_add(segment.memory_size) {
                book.data.push((segment.address, end));
            }
        }
        book.data
            .extend(data_sections.iter().filter(|(start, end)| start < end));
        book.data.sort_unstable();
        // One range for overlapping ones, so the search finds the last start.
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(book.data.len());
        for (start, end) in book.data.drain(..) {
            match merged.last_mut() {
                Some(last) if start <= last.1 => last.1 = last.1.max(end),
                _ => merged.push((start, end)),
            }
        }
        book.data = merged;
        book.landings_complete = book.scan_landings(image);
        if image.info.format == "macho" {
            book.read_cf_strings(image, cf_string_sections);
        }
        book
    }

    /// What the book says is at `address`: a constant `CFString`, a landing,
    /// or data.
    pub fn lookup(&self, address: u64) -> Option<AddressName> {
        if let Some(characters) = self.cf_strings.get(&address) {
            return Some(AddressName::CfString(characters.clone()));
        }
        if self.landings.binary_search(&address).is_ok() {
            return Some(AddressName::Landing);
        }
        let within = |ranges: &[(u64, u64)]| {
            ranges
                .partition_point(|&(start, _)| start <= address)
                .checked_sub(1)
                .is_some_and(|index| address < ranges[index].1)
        };
        if within(&self.data) {
            return Some(AddressName::Data);
        }
        (address.is_multiple_of(16) && within(&self.code)).then_some(AddressName::Code)
    }

    fn scan_landings(&mut self, image: &crate::image::Image) -> bool {
        let architecture = image.info.architecture.as_str();
        let x86 = matches!(architecture, "x86_64" | "x86");
        if !x86 && architecture != "aarch64" {
            return true;
        }
        // The most `read_code` reads at once.
        const WINDOW: usize = 1 << 16;
        let mut scanned = 0_u64;
        let mut complete = true;
        'segments: for section in image
            .info
            .segments
            .iter()
            .filter(|segment| segment.executable)
        {
            let size = section.file_size.min(section.memory_size);
            let mut offset = 0_u64;
            while offset < size {
                if scanned >= MAX_LANDING_SCAN_BYTES {
                    complete = false;
                    break 'segments;
                }
                let want = (size - offset).min(WINDOW as u64) as usize;
                let start = section.address + offset;
                // A window the image does not read as code is skipped, and
                // the scan is then incomplete.
                let bytes = match image.read_code(start, want) {
                    Ok(bytes) if !bytes.is_empty() => bytes,
                    _ => {
                        complete = false;
                        offset += want as u64;
                        continue;
                    }
                };
                scanned += bytes.len() as u64;
                if x86 {
                    // `endbr64` (F3 0F 1E FA) and `endbr32` (F3 0F 1E FB).
                    for (at, window) in bytes.windows(4).enumerate() {
                        if window[..3] == [0xf3, 0x0f, 0x1e] && matches!(window[3], 0xfa | 0xfb) {
                            self.landings.push(start + at as u64);
                        }
                    }
                    // A landing across two windows is read again at the next.
                    offset += bytes.len().saturating_sub(3).max(1) as u64;
                } else {
                    // `bti c` (D503245F) and `bti jc` (D50324DF), aligned.
                    let skip = (4 - (start % 4) as usize) % 4;
                    for (at, word) in bytes
                        .get(skip..)
                        .unwrap_or_default()
                        .chunks_exact(4)
                        .enumerate()
                    {
                        let word = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
                        if matches!(word, 0xd503_245f | 0xd503_24df) {
                            self.landings.push(start + (skip + at * 4) as u64);
                        }
                    }
                    offset += bytes.len() as u64;
                }
            }
        }
        self.landings.sort_unstable();
        self.landings.dedup();
        complete
    }

    /// Every row of the image's `__cfstring` sections that is an 8-bit
    /// constant string: `{isa, flags, characters, length}`, the class
    /// reference bound to `___CFConstantStringClassReference`, the flags
    /// `0x7c8`, and `length` bytes of text then a NUL at `characters`.
    fn read_cf_strings(&mut self, image: &crate::image::Image, sections: &[(u64, u64)]) {
        for &(start, end) in sections {
            let mut row = start;
            while row.saturating_add(32) <= end && self.cf_strings.len() < MAX_CF_STRINGS {
                if let Some(text) = cf_string_at(image, row) {
                    self.cf_strings.insert(row, text);
                }
                row += 32;
            }
        }
    }
}

fn cf_string_at(image: &crate::image::Image, row: u64) -> Option<Vec<u8>> {
    let words = image.read_mapped_bytes(row, 32).ok()?.bytes;
    let word = |at: usize| -> Option<u64> {
        Some(u64::from_le_bytes(words.get(at..at + 8)?.try_into().ok()?))
    };
    if word(8)? & 0xffff_ffff != 0x7c8 {
        return None;
    }
    let length = word(24)?;
    if length > MAX_CF_CHARACTERS {
        return None;
    }
    let isa = crate::macho_fixups::fixed_pointer(image, row).ok()??;
    let class = isa.import.as_ref()?.name.as_deref()?;
    if class != "___CFConstantStringClassReference" {
        return None;
    }
    let characters = crate::macho_fixups::fixed_pointer(image, row + 16).ok()??;
    let target = characters.value? & 0x00ff_ffff_ffff_ffff;
    let read = image
        .read_mapped_bytes(target, usize::try_from(length).ok()? + 1)
        .ok()?
        .bytes;
    let (text, nul) = read.split_at(usize::try_from(length).ok()?);
    (nul == [0] && text.iter().all(|&byte| byte != 0)).then(|| text.to_vec())
}

/// The constants of `function` printed under the names layer: those of the
/// constant-literal rules, and for the others the rules of this module.
pub(crate) fn resolve(
    function: &Function,
    callees: &dyn CalleeSource,
    ir: &crate::ir::FunctionIr,
    table: &CallTable,
    profile: &'static super::profile::SemanticProfile,
    function_starts: bool,
) -> super::literals::Constants {
    let callee_types = profile
        .has_callee_types()
        .then(|| super::profile::without_callee_types(profile));
    // Data the text only reads or writes through: named where it does so
    // (`Constants::place`), and left a constant for every other rule.
    let places = std::cell::RefCell::new(HashMap::new());
    let beside = std::cell::OnceCell::new();
    let counts = |id: ValueId| {
        let beside = beside.get_or_init(|| Beside::of(function, table));
        beside.counts(function, callees, table, id)
    };
    let hook = |id: ValueId, address: u64, bits: u16, uses: Uses, reserved: &HashSet<String>| {
        let proven = function.value(id).address & 1 == 1 || computed(function, ir, id, address);
        // No reader may take the number of an address the loader moves.
        let moves = super::address_constants::moves(function, id);
        if uses.other || uses.offset && !moves || !proven {
            return None;
        }
        let read_elsewhere = uses.argument || uses.value || uses.compare || uses.offset;
        if uses.address {
            if (moves || !read_elsewhere)
                && callees.address_name(address) == Some(AddressName::Data)
            {
                places.borrow_mut().insert(
                    id,
                    Shown {
                        text: format!("&g_{address:x}"),
                        shape: Shape::Name,
                        address,
                        comment: String::new(),
                    },
                );
            }
            if !(moves && read_elsewhere) {
                return None;
            }
        }
        shown(function, callees, table, id, address, bits, uses, reserved)
    };
    let mut constants = super::literals::resolve_hooked(
        function,
        callees,
        function_starts,
        Some(&hook),
        &|id| passed_as_string(function, callees, table, callee_types, id) == Some(true),
        &counts,
    );
    constants.set_places(places.take());
    constants.add_moved(function, callees);
    constants.add_pointed(callees);
    constants
}

/// Whether the instructions compute the constant rather than hold it: no
/// instruction it comes from encodes it as a 32-bit immediate or
/// displacement (a 64-bit immediate of a relocated image is an address).
pub(crate) fn computed(
    function: &Function,
    ir: &crate::ir::FunctionIr,
    id: ValueId,
    address: u64,
) -> bool {
    let origin = function.value(id).origin;
    if function.origins.truncated(origin) {
        return false;
    }
    let members = function.origins.members(origin);
    if members.is_empty() {
        return false;
    }
    let Ok(narrow) = u32::try_from(address) else {
        // No 32-bit field holds it (a sign-extended one reaches only the
        // top and bottom 2 GiB, which no image here maps).
        return true;
    };
    let needle = narrow.to_le_bytes();
    members.iter().all(|&index| {
        let Some(insn) = function.insns.get(index as usize) else {
            return false;
        };
        let Some(instruction) = ir
            .blocks
            .get(insn.ir_block as usize)
            .and_then(|block| block.instructions.get(insn.ir_index as usize))
        else {
            return false;
        };
        let Some(bytes) = decode_hex(instruction.bytes.as_str()) else {
            return false;
        };
        !bytes.windows(4).any(|window| window == needle)
    })
}

pub(crate) fn decode_hex(text: &str) -> Option<Vec<u8>> {
    let text = text.as_bytes();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    text.chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

/// The rendering of one constant no constant-literal rule printed.
#[allow(clippy::too_many_arguments)]
fn shown(
    function: &Function,
    callees: &dyn CalleeSource,
    table: &CallTable,
    id: ValueId,
    address: u64,
    bits: u16,
    uses: Uses,
    reserved: &HashSet<String>,
) -> Option<Shown> {
    let as_value = uses.value || uses.compare || uses.offset;
    let cast = |text: String| {
        if as_value {
            format!("(uint{bits}_t){text}")
        } else {
            text
        }
    };
    let short = (!uses.offset && !uses.address)
        .then(|| given_string(function, callees, table, id, address))
        .flatten();
    if !uses.identity
        && let Some(text) = &short
    {
        return Some(Shown {
            text: cast(text.clone()),
            shape: Shape::String,
            address,
            comment: format!(" /* {address:#x} */"),
        });
    }
    match callees.address_name(address)? {
        AddressName::ImportThunk(name) => {
            if super::address_constants::stub_is_another(function, id)
                || !super::literals::identifier(&name)
                || super::literals::printer_name(&name)
                || reserved.contains(&name)
            {
                return None;
            }
            Some(Shown {
                text: cast(name),
                shape: Shape::Name,
                address,
                comment: format!(" /* {address:#x}, import thunk */"),
            })
        }
        // Only the code's own address of it: a computation may end anywhere.
        AddressName::Code if uses.offset || !super::address_constants::moves(function, id) => None,
        AddressName::Landing | AddressName::Code => Some(Shown {
            text: cast(format!("sub_{address:x}")),
            shape: Shape::Name,
            address,
            comment: " /* inferred function start */".to_owned(),
        }),
        AddressName::CfString(characters) => {
            let mut bytes = characters;
            bytes.push(0);
            let literal = super::literals::string_literal(
                &StringWindow {
                    bytes,
                    previous: Some(0),
                    pure: true,
                    wide: false,
                },
                address,
            )?;
            if literal.truncated.is_some() {
                return None;
            }
            Some(Shown {
                text: cast(format!("CFSTR({})", literal.text)),
                shape: Shape::String,
                address,
                comment: format!(" /* {address:#x} */"),
            })
        }
        AddressName::Data => {
            let mut shown = Shown {
                text: cast(format!("&g_{address:x}")),
                shape: Shape::Name,
                address,
                comment: String::new(),
            };
            if let Some(text) = short {
                let literal = super::literals::Literal {
                    text,
                    truncated: None,
                };
                shown.hold(&literal);
            }
            Some(shown)
        }
    }
}

/// Whether every call the constant is passed to takes it as a `char *`;
/// `None` where it is passed to none.
fn passed_as_string(
    function: &Function,
    callees: &dyn CalleeSource,
    table: &CallTable,
    callee_types: Option<&'static super::profile::SemanticProfile>,
    id: ValueId,
) -> Option<bool> {
    let mut passed = None;
    for call in &table.calls {
        for (index, arg) in call.args.iter().enumerate() {
            if arg.value != id {
                continue;
            }
            if !char_pointer_parameter(function, callees, call, callee_types, index, arg.place) {
                return Some(false);
            }
            passed = Some(true);
        }
    }
    passed
}

/// Whether every call the constant is passed to reads it up to its NUL and no
/// further; `None` where it is passed to none.
fn read_to_nul(
    function: &Function,
    callees: &dyn CalleeSource,
    table: &CallTable,
    id: ValueId,
) -> Option<bool> {
    let mut passed = None;
    for call in &table.calls {
        for (index, arg) in call.args.iter().enumerate() {
            if arg.value != id {
                continue;
            }
            let ends = call.arity == Source::Prototype
                && prototype_row(function, callees, call).is_some_and(|row| {
                    READ_TO_NUL.contains(&row.symbol())
                        && (row.params().nth(index)).is_some_and(|param| char_pointer(param.ty))
                });
            if !ends {
                return Some(false);
            }
            passed = Some(true);
        }
    }
    passed
}

/// What the calls of a function take beside a value.
struct Beside {
    users: HashMap<ValueId, Vec<super::literals::User>>,
    calls: HashMap<ValueId, Vec<usize>>,
}

impl Beside {
    fn of(function: &Function, table: &CallTable) -> Self {
        let mut calls: HashMap<ValueId, Vec<usize>> = HashMap::new();
        for (at, call) in table.calls.iter().enumerate() {
            for arg in &call.args {
                calls.entry(arg.value).or_default().push(at);
            }
        }
        Self {
            users: super::literals::users(function),
            calls,
        }
    }

    /// The numbers the calls that take the constant, straight or as what a
    /// choice gives, take with it.
    fn counts(
        &self,
        function: &Function,
        callees: &dyn CalleeSource,
        table: &CallTable,
        id: ValueId,
    ) -> Vec<u64> {
        let mut counts = Vec::new();
        let mut reached = vec![id];
        let mut next = 0;
        while let Some(&value) = reached.get(next) {
            next += 1;
            for &call in self.calls.get(&value).map_or(&[][..], Vec::as_slice) {
                let call = &table.calls[call];
                let mut places = (0..call.args.len()).filter(|&at| call.args[at].value == value);
                if places.all(|at| format_parameter(function, callees, call, at)) {
                    continue;
                }
                for arg in &call.args {
                    if let Op::Const(count) = function.value(arg.value).op
                        && function.value(arg.value).class == Class::Int
                        // The address of something is no number of bytes.
                        && !super::address_constants::moves(function, arg.value)
                        && let Ok(count) = u64::try_from(count.get())
                        && !counts.contains(&count)
                    {
                        counts.push(count);
                    }
                }
            }
            for user in self.users.get(&value).map_or(&[][..], Vec::as_slice) {
                if let super::literals::User::Value(reader) = *user
                    && matches!(
                        function.value(reader).op,
                        Op::Phi { .. } | Op::Select { .. }
                    )
                    && reached.len() < MAX_GIVEN
                    && !reached.contains(&reader)
                {
                    reached.push(reader);
                }
            }
        }
        counts
    }
}

/// Whether the constant reaches calls only, each of which reads it up to its
/// NUL, straight or as what a choice gives (`s != 0 ? s : ""`), beside
/// comparisons of it and reads of its first character.
fn given_as_string(
    function: &Function,
    callees: &dyn CalleeSource,
    table: &CallTable,
    id: ValueId,
) -> bool {
    let users = super::literals::users(function);
    let mut reached = vec![id];
    let mut passed = false;
    let mut next = 0;
    while let Some(&value) = reached.get(next) {
        next += 1;
        if next > MAX_GIVEN || function.value(value).bits != 64 {
            return false;
        }
        for user in users.get(&value).map_or(&[][..], Vec::as_slice) {
            let super::literals::User::Value(reader) = *user else {
                return false;
            };
            match function.value(reader).op {
                Op::Phi { .. } if function.value(reader).class == Class::Int => {
                    if !reached.contains(&reader) {
                        reached.push(reader);
                    }
                }
                Op::Select { c, .. } if c != value => {
                    if !reached.contains(&reader) {
                        reached.push(reader);
                    }
                }
                Op::Cmp {
                    pred: Pred::Eq | Pred::Ne,
                    ..
                } => {}
                Op::Load { addr, .. } if addr == value && function.value(reader).bits == 8 => {}
                // A register that holds it at a call which does not take it is
                // no use of it.
                Op::Call(ref site) => {
                    if matches!(site.target, Target::Indirect { value: target } if target == value)
                    {
                        return false;
                    }
                    match read_to_nul(function, callees, table, value) {
                        Some(false) => return false,
                        Some(true) => passed = true,
                        None => {}
                    }
                }
                _ => return false,
            }
        }
    }
    passed
}

/// The literal of the string at `address` that every call the constant is
/// passed to reads up to its NUL: one of fewer than two characters, or one no
/// other string ends before, such as the first after a jump table. A `char *`
/// alone says neither that a string starts there, `f(p, p + 5)`, nor that it
/// ends at the first NUL, `f("a\0b", n)`.
fn given_string(
    function: &Function,
    callees: &dyn CalleeSource,
    table: &CallTable,
    id: ValueId,
    address: u64,
) -> Option<String> {
    if !given_as_string(function, callees, table, id) {
        return None;
    }
    let source = callees.constant_literals()?;
    let window = source.string_window(address, GIVEN_STRING_BYTES)?;
    if window.pure {
        // A string section of strings only is the constant-literal rules'
        // own. A section that may hold UTF-16 text too holds the bytes of a
        // `char *` here, as the callee reads them.
        return None;
    }
    let end = window.bytes.iter().position(|&byte| byte == 0)?;
    let text = window.bytes[..end].to_vec();
    // One character or none after a NUL or text (the tail a linker shares of
    // a longer string, `"..."` then `"."`) is a string's; after anything
    // else it may be a number's.
    let shown = match text.as_slice() {
        [] => window.previous.is_none_or(text_byte),
        [c] => (0x20..0x7f).contains(c) && window.previous.is_none_or(text_byte),
        _ => text.iter().all(|&byte| byte != 0 && text_byte(byte)),
    };
    if !shown {
        return None;
    }
    let mut bytes = text;
    bytes.push(0);
    super::literals::string_literal(
        &StringWindow {
            bytes,
            previous: Some(0),
            pure: true,
            wide: false,
        },
        address,
    )
    .map(|literal| literal.text)
}

/// A NUL, or a byte of text: printable ASCII, tab, line feed or return.
fn text_byte(byte: u8) -> bool {
    byte == 0 || (0x20..0x7f).contains(&byte) || matches!(byte, 9 | 10 | 13)
}

/// The prototype of the callee of a call whose arguments it gave.
fn prototype_row(
    function: &Function,
    callees: &dyn CalleeSource,
    call: &super::calls::RecoveredCall,
) -> Option<protos::Prototype> {
    let callee = if let Some(import) = call.import {
        let transfer = function.imports.get(import as usize)?;
        Callee::Import {
            library: &transfer.target.library.text,
            name: transfer.target.name.as_ref().map(|name| name.text.as_str()),
            ordinal: transfer.target.ordinal,
        }
    } else if let Some(slot) = call.slot {
        Callee::Slot(slot)
    } else {
        Callee::Address(call.target?)
    };
    let prototype = (callees.prototype(&callee)).and_then(super::calls::Prototype::of_integers)?;
    protos::by_row_id(protos::RowId(prototype.row))
}

/// Whether the parameter `index` of the callee is the format of a variadic
/// function, which ends at its NUL whatever is passed with it.
fn format_parameter(
    function: &Function,
    callees: &dyn CalleeSource,
    call: &super::calls::RecoveredCall,
    index: usize,
) -> bool {
    prototype_row(function, callees, call).is_some_and(|row| {
        row.is_variadic()
            && index + 1 == row.params().count()
            && (row.params().nth(index)).is_some_and(|param| char_pointer(param.ty))
    })
}

fn char_pointer_parameter(
    function: &Function,
    callees: &dyn CalleeSource,
    call: &super::calls::RecoveredCall,
    callee_types: Option<&'static super::profile::SemanticProfile>,
    index: usize,
    place: ArgPlace,
) -> bool {
    if call.arity == Source::Prototype {
        let Some(row) = prototype_row(function, callees, call) else {
            return false;
        };
        return row
            .params()
            .nth(index)
            .is_some_and(|param| char_pointer(param.ty));
    }
    // A direct call no prototype types: the type its own text gives the
    // parameter in this argument's register.
    let (Some(profile), Some(target), ArgPlace::Register(var)) = (callee_types, call.target, place)
    else {
        return false;
    };
    if call.kind != super::calls::CalleeKind::Address
        && call.kind != super::calls::CalleeKind::Symbol
    {
        return false;
    }
    let Some(convention) = call.convention else {
        return false;
    };
    let name = function.var_name(var);
    let Some(position) = super::calls::argument_registers(convention)
        .iter()
        .position(|register| *register == name)
    else {
        return false;
    };
    callees
        .body_signature(target, profile)
        .and_then(|signature| signature.params.get(position).cloned().flatten())
        .is_some_and(|ty| matches!(ty.spelling(), "char *" | "const char *"))
}

/// A pointer to plain `char`, `const` or not.
fn char_pointer(ty: protos::TypeRef) -> bool {
    match ty.resolved().kind() {
        protos::TypeKind::Pointer { pointee, .. } => matches!(
            pointee.resolved().kind(),
            protos::TypeKind::Int(protos::IntKind::Char)
        ),
        _ => false,
    }
}

#[cfg(test)]
#[path = "names_tests.rs"]
mod tests;
