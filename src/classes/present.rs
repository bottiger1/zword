//! Read-time presentation of classes in the one-call answers of
//! `decompile`, `callees` and `callers`.
//!
//! Stored pseudocode and indexes are never rewritten. After an answer is
//! built (and annotated), this module adds what the class model says,
//! marked inferred:
//!
//! - `decompile`: when the page holds indirect calls and the binary has
//!   classes, `classes.virtual_calls` lists each resolved virtual call. When
//!   the object's class is known exactly, the callee expression of the call
//!   is printed as the slot function's name if the line spells it
//!   `(**(T*)(*(T*)X + 0xK))`. Otherwise (and when the line spells it some
//!   other way) the indirect call stays and `// virtual: Name` is appended
//!   to the line, with `, overridden in Class` when a derived class
//!   overrides the slot of the object's static type; `--readable` prints
//!   such a name in place of the callee too, marked as a guess. A call to a
//!   slot function that the tables do not name (`sub_...`) shows
//!   `Class::slot_N`. Lines are never added or removed.
//! - `decompile`: the address of a table proven to be a class's vtable
//!   ([`vtable_basis`]) prints as `&Class::vftable` instead of
//!   `&g_<address>` ([`vtable_name`]); `classes.vtables` lists the tables
//!   named. `--readable` also names those that only have the form of a
//!   vtable, and the `// assumes:` line lists them.
//! - `decompile`, with or without classes: the declaration shows the
//!   parameter types the function's own Itanium symbol spells when their
//!   count is the decompiler's and each takes one integer location, and a
//!   32-bit result when every return zero-extends one. `classes.signature`
//!   says so: the types are metadata, their placement is inferred, and the
//!   return type is `unresolved` unless the returns show its width. A
//!   declaration a saved signature (declared, debug_info or imported) or an
//!   annotation already rewrote is left as it is; when the function has a
//!   saved signature, `classes.signature` still reports the symbol's types
//!   and `saved_signature` compares the two and marks a conflict.
//! - `callees`: `virtual_callees`, the resolved virtual calls of the
//!   function.
//! - `callers`: for a function a vtable holds, `virtual_callers`, the
//!   virtual call sites in candidate functions that resolve to it.
//!
//! An answer for a function without such a symbol in a binary without
//! classes, or on a page without indirect calls, is returned unchanged,
//! byte for byte.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Value, json};

use super::{
    ClassModel, SlotTarget, demangle,
    persist::{self, CallsKey, CallsRecord, RecordedCall, RecordedParameter},
    virtual_calls::{self, VirtualCall},
};
use crate::{
    decompile::tokens::{EntityRef, TokenKind},
    function_index::FunctionIndex,
    onecall::{Session, Tool, hex},
};

/// Candidate functions searched for the virtual callers of one function.
pub const MAX_CALLER_CANDIDATES: usize = 64;
/// The fewest of them a call analyses before its budget ends the search. The
/// first one pays for the tables of the image, which every call computes
/// again.
const MIN_CALLER_CANDIDATES: usize = 6;

/// Whether a caller search with this many functions analysed and stored, and
/// this many failed, ends when its time is over. What is stored is there for
/// a repeated call, and what failed is tried again by it: with nothing
/// stored yet the search goes on, or the repeat would end at the same place.
fn caller_search_ends(stored: usize, failed: usize, time_ended: impl Fn() -> bool) -> bool {
    stored > 0 && stored + failed >= MIN_CALLER_CANDIDATES && time_ended()
}
const MAX_ROWS: usize = 256;

const NOTE: &str = "Virtual calls resolved from the class model (RTTI, vtables) and the \
    function's data flow: the class of the object and the call's target are inferred. \
    dynamic: true means the object's class is known exactly (a vtable stored into it, or a \
    constructor called on it); otherwise it is a static type and an override in a derived \
    class may run instead (listed as overriders). Pass classes false for the answer without them.";

const INHERITED_NOTE: &str = "Class::slot_N/*~*/ names a function after a base class that several \
    classes may have it from, or after one of several classes whose vtables hold it; it may \
    also be functions of those classes with the same code. \
    Decompile the function for the classes.";

/// Add class facts to a one-call answer. `shape` turns the full answer
/// into the requested detail.
/// With `readable` (the `--readable` view), the class layer also types
/// parameters by guesses (`fields::apply`), counted in `classes.readable`.
pub fn finish(
    session: &Session<'_>,
    tool: Tool,
    enabled: bool,
    readable: bool,
    answer: Value,
    shape: impl FnOnce(Value) -> Value,
) -> Value {
    if !enabled || !answer.is_object() {
        return shape(answer);
    }
    let addition = match tool {
        Tool::Decompile => decompile(session, &answer, readable),
        Tool::Callees => callees(session, &answer),
        Tool::Callers => callers(session, &answer),
        _ => None,
    };
    let mut shaped = shape(answer);
    if let Some(addition) = addition
        && shaped.is_object()
    {
        addition.apply(&mut shaped);
        // The answer as a whole says so too, before anything else it notes.
        if let Some(unfinished) = shaped["virtual_callers"]["unfinished"].as_str() {
            let note = match shaped["note"].as_str() {
                Some(note) => format!("{unfinished} {note}"),
                None => unfinished.to_owned(),
            };
            shaped["note"] = json!(note);
            shaped["status"] = json!("partial");
        }
    }
    // The class model needs the reference index, built within the call's
    // budget: when the budget ended first, the layer is left out and the
    // answer says so, rather than showing what the model gives without
    // the index. What the layer gives without the index (a signature read
    // from the function's own symbol) stays, and the answer still says the
    // rest is left out.
    if session.references_pending() && shaped.is_object() {
        let classes = shaped
            .as_object_mut()
            .expect("an object")
            .entry("classes")
            .or_insert_with(|| json!({}));
        if let Some(classes) = classes.as_object_mut() {
            classes.insert("status".into(), json!("preparing"));
            let key = if classes.contains_key("note") {
                "left_out"
            } else {
                "note"
            };
            classes.insert(
                key.into(),
                json!(
                    "The class layer (virtual calls, class-typed declarations) is left out: the \
                     reference index it needs was not built within the time budget. Ask again to \
                     continue building it."
                ),
            );
        }
    }
    shaped
}

/// The line a printed text (`decompile --text`) starts with, after a
/// `// partial:` line, when the class layer was left out for the budget:
/// the JSON answer says so in `classes`, the text alone would not.
pub const LEFT_OUT_LINE: &str =
    "// classes: left out (the reference index was not built within the time budget; ask again)";

/// The text of a decompile answer to print alone: `pseudocode`, with
/// [`LEFT_OUT_LINE`] when the answer's class layer is preparing.
pub fn text_with_notice(answer: &Value, pseudocode: &str) -> String {
    if answer["classes"]["status"] != "preparing" {
        return pseudocode.to_owned();
    }
    let mut out = String::with_capacity(pseudocode.len() + LEFT_OUT_LINE.len() + 1);
    let rest = match pseudocode.split_once('\n') {
        Some((first, rest)) if first.starts_with("// partial:") => {
            out.push_str(first);
            out.push('\n');
            rest
        }
        _ => pseudocode,
    };
    out.push_str(LEFT_OUT_LINE);
    out.push('\n');
    out.push_str(rest);
    out
}

/// The lines the class layer prints before a function: the definitions of
/// the class structures it uses, then the lines saying what an inferred
/// `this` class and the class in the function's name rest on.
pub(crate) fn lines_before(classes: &Value) -> Vec<&str> {
    classes["fields"]["definition"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .chain(classes["this_line"].as_str())
        .chain(classes["class_line"].as_str())
        .collect()
}

/// Finish the text of a decompile answer for printing: drop the stored
/// lines the class layer left out (structures of the function no
/// expression uses any more) and print [`lines_before`] it (after a
/// `// partial:` line). Called last, after every other view.
pub fn show_definitions(session: &Session<'_>, answer: &mut Value) {
    let Some(text) = answer["pseudocode"].as_str() else {
        return;
    };
    let definition = lines_before(&answer["classes"]);
    if definition.is_empty() && !text.contains(super::fields::HIDDEN_LINE) {
        return;
    }
    let mut out = String::with_capacity(text.len());
    let mut lines = text.split_terminator('\n').peekable();
    if let Some(first) = lines.peek()
        && first.starts_with("// partial:")
    {
        out.push_str(first);
        out.push('\n');
        lines.next();
    }
    if let Some(shown) = session.shown_lines.borrow_mut().as_mut() {
        let all: Vec<&str> = text.split_terminator('\n').collect();
        shown.retain(|at| all.get(at) != Some(&super::fields::HIDDEN_LINE));
        shown.insert(usize::from(!out.is_empty()), definition.len());
    }
    for line in definition {
        out.push_str(line);
        out.push('\n');
    }
    for line in lines {
        if line != super::fields::HIDDEN_LINE {
            out.push_str(line);
            out.push('\n');
        }
    }
    answer["pseudocode"] = json!(out);
}

/// What one answer gets.
struct Addition {
    /// Rewritten pseudocode text, or per-line texts in evidence mode.
    pseudocode: Option<String>,
    line_texts: Vec<(usize, String)>,
    key: &'static str,
    value: Value,
}

impl Addition {
    fn apply(self, shaped: &mut Value) {
        if let Some(text) = self.pseudocode
            && shaped["pseudocode"].is_string()
        {
            shaped["pseudocode"] = json!(text);
        }
        if let Some(lines) = shaped["lines"].as_array_mut() {
            for (position, text) in self.line_texts {
                if let Some(row) = lines.get_mut(position) {
                    row["class_text"] = json!(text);
                }
            }
        }
        shaped[self.key] = self.value;
    }
}

fn parse_hex(value: &Value) -> Option<u64> {
    let digits = value.as_str()?.strip_prefix("0x")?;
    if digits.is_empty() || digits.len() > 16 {
        return None;
    }
    u64::from_str_radix(digits, 16).ok()
}

/// The short name of a function for pseudocode: the qualified name of its
/// symbol without parameters, or `None`.
fn short_name(index: &FunctionIndex, address: u64, macho: bool) -> Option<String> {
    let function = index.at_entry(address)?;
    let name = index.function_name(&function)?;
    if name.inferred_from.is_some() {
        return None;
    }
    let raw = if macho {
        name.name.strip_prefix('_').unwrap_or(name.name)
    } else {
        name.name
    };
    if raw.starts_with("_Z") {
        return demangle::itanium_symbol(raw).map(|symbol| symbol.qualified);
    }
    if raw.starts_with('?') {
        return crate::demangle_msvc::qualified_name(raw);
    }
    if raw.starts_with("sub_") {
        return None;
    }
    Some(name.name.to_owned())
}

/// The name the text of the function at `entry` gives the slot function at
/// `address`, which has none of its own. A name after an inferred base, and
/// one after the first of several classes, has the mark of a guess,
/// `Shape::slot_1/*~*/`, in every view: the line that says what it rests on is
/// only before the function itself, whose own name in its text needs no mark.
fn called_name(model: &ClassModel, entry: u64, address: u64) -> Option<String> {
    let mut name = model.function_name(address)?;
    let guess = match model.naming(address)? {
        super::Naming::Table(..) => false,
        super::Naming::Base(..) => true,
        super::Naming::First(..) => virtual_calls::classes_of_holders(model, address).len() > 1,
    };
    if address != entry && guess {
        name.push_str(crate::decompile::guesses::MARKER);
    }
    Some(name)
}

/// The name a resolved call shows, and whether the slot is pure.
fn call_name(model: &ClassModel, index: &FunctionIndex, call: &VirtualCall) -> (String, bool) {
    let macho = model.format == "macho";
    match &call.target {
        Some(SlotTarget::Code(function)) => match short_name(index, *function, macho) {
            Some(name) if name != "_purecall" && name != "__cxa_pure_virtual" => (name, false),
            Some(_) => (call.slot_name(model), true),
            None => (call.slot_name(model), false),
        },
        Some(SlotTarget::Import(name)) => {
            (call.slot_name(model), super::itanium::pure_routine(name))
        }
        _ => (call.slot_name(model), false),
    }
}

/// The code of the x86-64 function at `entry`, where a row of the unwind
/// tables covers all of it and it has no way back to its caller: neither a
/// return nor a jump that leaves it.
pub(super) fn endless(image: &crate::image::Image, entry: u64) -> Option<Vec<u8>> {
    use iced_x86::{Decoder, DecoderOptions, FlowControl};
    const MAX_BYTES: u64 = 4096;
    if image.info.architecture != "x86_64" {
        return None;
    }
    let row = image
        .x64_unwind_row(entry)
        .filter(|row| row.start == entry && row.end - row.start <= MAX_BYTES)?;
    let size = (row.end - row.start) as usize;
    let code = image.read_mapped_prefix(entry, size).ok()?.bytes;
    let endless = code.len() == size
        && Decoder::with_ip(64, &code, entry, DecoderOptions::NONE)
            .into_iter()
            .all(|instruction| {
                !instruction.is_invalid()
                    && match instruction.flow_control() {
                        FlowControl::Return | FlowControl::IndirectBranch => false,
                        FlowControl::UnconditionalBranch | FlowControl::ConditionalBranch => {
                            row.contains(&instruction.near_branch_target())
                        }
                        _ => true,
                    }
            });
    endless.then_some(code)
}

/// Whether `code`, which does not return, is the `_purecall` of Microsoft's
/// runtime (it calls the handler set for it, if any, and ends the process)
/// or one of the routines of libstdc++, by the message they write.
pub(super) fn runtime_stub(image: &crate::image::Image, entry: u64, code: &[u8]) -> bool {
    use iced_x86::{Decoder, DecoderOptions, Mnemonic};
    const MESSAGES: [&[u8]; 2] = [
        b"pure virtual method called\n",
        b"deleted virtual method called\n",
    ];
    // sub rsp, 28h; call handler; test rax, rax; je over; call rax (or
    // through Control Flow Guard); over: call abort; int3
    let handler = || {
        let rest = code.strip_prefix(&[0x48, 0x83, 0xec, 0x28, 0xe8])?;
        let rest = rest.get(4..)?.strip_prefix(&[0x48, 0x85, 0xc0, 0x74])?;
        let rest = match rest.strip_prefix(&[2, 0xff, 0xd0]) {
            Some(rest) => rest,
            None => rest.strip_prefix(&[6, 0xff, 0x15])?.get(4..)?,
        };
        let rest = rest.strip_prefix(&[0xe8])?.get(4..)?;
        rest.iter().all(|&byte| byte == 0xcc).then_some(())
    };
    handler().is_some()
        || Decoder::with_ip(64, code, entry, DecoderOptions::NONE)
            .into_iter()
            .filter(|instruction| {
                instruction.mnemonic() == Mnemonic::Lea && instruction.is_ip_rel_memory_operand()
            })
            .any(|instruction| {
                let address = instruction.ip_rel_memory_address();
                MESSAGES.iter().any(|message| {
                    image
                        .read_mapped_prefix(address, message.len())
                        .is_ok_and(|read| read.bytes == *message)
                })
            })
}

/// Whether tables of classes that have no base in common hold `function`:
/// no function of a class stands in both.
fn of_unrelated_classes(model: &ClassModel, function: u64) -> bool {
    /// Classes compared with each other.
    const MAX_CLASSES: usize = 64;
    let lines: Vec<BTreeSet<usize>> = model
        .slot_functions
        .get(&function)
        .into_iter()
        .flatten()
        .filter_map(|&(table, _)| model.vtables[table].class)
        .collect::<BTreeSet<usize>>()
        .into_iter()
        .take(MAX_CLASSES)
        .map(|class| super::export::with_bases(model, class))
        .collect();
    lines
        .iter()
        .enumerate()
        .any(|(position, one)| lines[..position].iter().any(|other| one.is_disjoint(other)))
}

/// The names annotated for functions.
pub(super) struct StatedNames<'a, 's> {
    session: &'a Session<'s>,
    set: Option<Arc<crate::annotations::AnnotationSet>>,
    /// Whether a function is the routine of pure slots, as found.
    stubs: std::cell::RefCell<HashMap<u64, bool>>,
}

impl<'a, 's> StatedNames<'a, 's> {
    /// Those an answer of `session` shows.
    fn of(session: &'a Session<'s>) -> Self {
        let mut names = Self::all(session);
        names.set = names.set.filter(|_| session.annotations_shown.get());
        names
    }

    pub(super) fn all(session: &'a Session<'s>) -> Self {
        let set = crate::annotations::load(session.root, session.binary_id)
            .ok()
            .filter(|set| set.kind(crate::annotations::FUNCTION_NAME).next().is_some());
        Self {
            session,
            set,
            stubs: std::cell::RefCell::default(),
        }
    }

    pub(super) fn name(&self, function: u64) -> Option<String> {
        crate::annotations::present::function_shown(self.set.as_deref()?, function)
    }

    /// Whether `function` is the routine that stands in the slots of pure
    /// virtual functions, as far as its code and its places tell. One that
    /// only does not return may be a function of the class (`fatal`).
    fn stub(&self, function: u64) -> bool {
        if let Some(&known) = self.stubs.borrow().get(&function) {
            return known;
        }
        let stub = || {
            let Ok(Ok((_, image))) = self.session.image() else {
                return false;
            };
            let Some(code) = endless(image, function) else {
                return false;
            };
            runtime_stub(image, function, &code)
                || super::tools::prepared(self.session, false)
                    .ok()
                    .and_then(std::result::Result::ok)
                    .is_some_and(|(_, model)| of_unrelated_classes(&model, function))
        };
        let stub = stub();
        self.stubs.borrow_mut().insert(function, stub);
        stub
    }

    /// The name that says which function a call through a slot with
    /// `function` in it is meant for. The routine that stands in the slots
    /// of pure virtual functions says it of none.
    fn slot(&self, function: u64) -> Option<String> {
        self.name(function)
            .filter(|name| !super::itanium::pure_routine(name) && !self.stub(function))
    }

    /// [`Self::slot`] for `call`, whose symbol may tell the same.
    fn of_call(&self, call: &RecordedCall) -> Option<String> {
        call.target
            .filter(|_| call.row["pure"] != true)
            .and_then(|function| self.slot(function))
    }

    /// The row of `call` with the names annotated for its target and the
    /// functions that may run instead, each said to be an annotation.
    fn row(&self, call: &RecordedCall) -> Value {
        let mut row = call.row.clone();
        if self.set.is_none() {
            return row;
        }
        let rename = |row: &mut Value, name: Option<String>| {
            if let Some(name) = name {
                row["name"] = json!(name);
                row["name_source"] = json!("annotation");
            }
        };
        rename(&mut row, self.of_call(call));
        for over in row
            .get_mut("overriders")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let name = parse_hex(&over["target"]).and_then(|function| self.slot(function));
            rename(over, name);
        }
        row
    }
}

/// The calls of the function at `entry` whose object has a class known
/// exactly, with the slot's function each then runs.
pub(crate) fn proven_callees(session: &Session<'_>, entry: u64) -> BTreeMap<u64, String> {
    let stated = StatedNames::of(session);
    calls_record(session, entry, None)
        .iter()
        .flat_map(|record| &record.calls)
        .filter(|call| call.row["dynamic"] == true && call.target.is_some())
        .map(|call| {
            let name = stated.of_call(call).unwrap_or_else(|| call.name.clone());
            (call.site, name)
        })
        .collect()
}

fn call_row(model: &ClassModel, index: &FunctionIndex, call: &VirtualCall) -> Value {
    let (name, pure) = call_name(model, index, call);
    let macho = model.format == "macho";
    let class = match (call.class, call.table) {
        (Some(class), _) => model.classes[class].name.clone(),
        (None, Some(table)) => model.vtables[table].class_name(model).into_owned(),
        (None, None) => "unknown".to_owned(),
    };
    let mut row = json!({
        "site": hex(call.site),
        "class": class,
        "slot": call.slot,
        "vtable_offset": hex(8 * call.slot as u64),
        "name": name,
        "basis": call.basis.name(),
        "dynamic": call.is_exact(),
        "inferred": true,
    });
    if call.unless_rebuilt {
        row["unless_rebuilt"] = json!(true);
    }
    if call.offset != 0 {
        row["subobject_offset"] = json!(call.offset);
    }
    match &call.target {
        Some(SlotTarget::Code(function)) => row["target"] = json!(hex(*function)),
        Some(SlotTarget::Import(import)) => row["import"] = json!(import),
        Some(SlotTarget::Null) => row["null_slot"] = json!(true),
        None if call.table.is_none() => {
            row["target"] =
                json!("no table of this class at this offset in the image: see overriders")
        }
        None => row["target"] = json!("past the end of the table read"),
    }
    if pure {
        row["pure"] = json!(true);
    }
    match &call.basis {
        virtual_calls::Basis::VtableStore { at } => row["evidence"] = json!(hex(*at)),
        virtual_calls::Basis::Constructor { call, function } => {
            row["evidence"] = json!(hex(*call));
            row["constructor"] = json!(hex(*function));
        }
        virtual_calls::Basis::ParameterType { index, spelled }
        | virtual_calls::Basis::AppliedType { index, spelled } => {
            row["parameter"] = json!(index);
            row["type"] = json!(spelled);
        }
        virtual_calls::Basis::ThisOfMethod => row["parameter"] = json!(1),
        virtual_calls::Basis::Callers {
            parameter, sites, ..
        } => {
            row["parameter"] = json!(parameter);
            row["callers"] = json!(sites);
        }
        virtual_calls::Basis::Constructed => {}
    }
    if !call.overriders.is_empty() {
        row["overriders"] = json!(
            call.overriders
                .iter()
                .map(|&(class, function)| {
                    let mut over = json!({
                        "class": model.classes[class].name,
                        "target": hex(function),
                    });
                    if let Some(name) = short_name(index, function, macho) {
                        over["name"] = json!(name);
                    }
                    over
                })
                .collect::<Vec<_>>()
        );
        if !call.overriders_proven {
            // Some are listed because their class's table holds them, not
            // because they are proven to differ from the static type's.
            row["overriders_proven"] = json!(false);
        }
    }
    if call.overriders_elsewhere {
        // Classes deriving other than through primary bases are not
        // followed: the list may leave some out.
        row["overriders_incomplete"] = json!(true);
        row["overriders_not_followed"] = json!(true);
    }
    if call.overriders_capped {
        // The list stopped at its bound: more classes may override.
        row["overriders_incomplete"] = json!(true);
        row["overriders_more"] = json!(true);
    }
    row
}

/// The mark of a class that holds only if no call before built another object
/// in the place of this one ([`VirtualCall::unless_rebuilt`]).
const UNLESS_REBUILT: &str = " (unless rebuilt)";

/// [`UNLESS_REBUILT`] when the call's row says so.
fn rebuilt_mark(row: &Value) -> &'static str {
    if row["unless_rebuilt"] == true {
        UNLESS_REBUILT
    } else {
        ""
    }
}

/// Overriding classes listed in a line's comment.
const MAX_NOTED_OVERRIDERS: usize = 3;

/// The comment for a virtual call printed with its static type's slot
/// function when the object's class is not known exactly and a derived
/// class overrides the slot: `virtual, overridden in Dog, Cat`. When that
/// is not proven for each (the static type's own table is not in the
/// image, and no symbol says whose member an entry is), the note lists a
/// class for each other entry the call may run, `virtual, entries of Dog,
/// Cat (whether each overrides Animal's is not known)`. When classes
/// deriving other than through primary bases were not followed, it says
/// so: `virtual, overridden in Dog; also classes deriving through other
/// bases may override it (not followed)`, or alone `virtual, classes
/// deriving through other bases may override it (not followed)`. A list
/// that stopped at its bound says `and at least N more`.
fn overridden_note(row: &Value) -> Option<String> {
    const ELSEWHERE: &str = "classes deriving through other bases may override it (not followed)";
    if row["dynamic"] == true {
        return None;
    }
    let more = row["overriders_more"] == true;
    let incomplete = row["overriders_not_followed"] == true;
    let mut classes: Vec<&str> = Vec::new();
    for class in row["overriders"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|over| over["class"].as_str())
    {
        if !classes.contains(&class) {
            classes.push(class);
        }
    }
    if classes.is_empty() {
        return incomplete.then(|| format!("virtual, {ELSEWHERE}"));
    }
    let own_unknown = row["overriders_proven"] == false;
    let mut note = String::from(if own_unknown {
        "virtual, entries of "
    } else {
        "virtual, overridden in "
    });
    note.push_str(&classes[..classes.len().min(MAX_NOTED_OVERRIDERS)].join(", "));
    if more {
        // At least the listed ones: the list stopped at its bound.
        let rest = classes.len().saturating_sub(MAX_NOTED_OVERRIDERS);
        note.push_str(&if rest > 0 {
            format!(" and at least {rest} more")
        } else {
            " and more not listed".to_owned()
        });
    } else if classes.len() > MAX_NOTED_OVERRIDERS {
        note.push_str(&format!(
            " and {} more",
            classes.len() - MAX_NOTED_OVERRIDERS
        ));
    }
    if own_unknown && let Some(class) = row["class"].as_str() {
        note.push_str(&format!(" (whether each overrides {class}'s is not known)"));
    }
    if incomplete {
        note.push_str("; also ");
        note.push_str(ELSEWHERE);
    }
    Some(note)
}

/// The callee expression of a virtual call at slot offset `k`, spelled
/// `(**(T*)(... + 0xK))` (or without `+ 0xK` for slot 0), when exactly one
/// such group in the line is followed by an argument list.
fn replace_callee(line: &str, k: u64, name: &str) -> Option<String> {
    let suffix = format!(" + 0x{k:x}))");
    let mut found = None;
    let bytes = line.as_bytes();
    let mut search = 0;
    while let Some(relative) = line[search..].find("(**(") {
        let start = search + relative;
        search = start + 1;
        // The matching close parenthesis.
        let mut depth = 0i32;
        let mut end = None;
        for (position, &byte) in bytes.iter().enumerate().skip(start) {
            match byte {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(position);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end?;
        if bytes.get(end + 1) != Some(&b'(') {
            continue;
        }
        let group = &line[start..=end];
        let matches = if k == 0 {
            !group.contains(" + 0x") && !group.contains(" - 0x")
        } else {
            group.ends_with(&suffix) && group.matches(" + 0x").count() == 1
        };
        if matches {
            if found.is_some() {
                return None;
            }
            found = Some((start, end));
        }
    }
    let (start, end) = found?;
    Some(format!("{}{}{}", &line[..start], name, &line[end + 1..]))
}

/// The declaration of a function typed from its own mangled symbol.
///
/// An Itanium symbol spells the parameter types of the function it names
/// and nothing about where they are passed or what is returned. The types
/// are metadata of the file; their placement on the decompiler's parameter
/// locations is inferred, and is shown only when the symbol's parameter
/// count is the decompiler's and every parameter takes exactly one integer
/// location. Anything else leaves the stored declaration as it is.
mod signature {
    use std::{
        collections::{BTreeSet, HashMap},
        sync::{Arc, Mutex, OnceLock},
    };

    use serde_json::{Value, json};

    use super::super::declared;
    use super::demangle::{self, ItaniumSymbol};
    use crate::{
        decompile::{
            SourceLine,
            tokens::{EntityRef, Token, TokenKind},
        },
        function_index::{Containing, FunctionIndex, NameKind},
        onecall::Session,
        types::{c, store},
    };

    /// Lines of one function read to check a declaration against its body.
    const MAX_BODY_LINES: usize = 1 << 16;
    /// Lines searched for the declaration: the inferred structure
    /// definitions and the assumptions comment come first.
    const MAX_HEADER_LINE: usize = 512;
    /// Bytes of one spelled parameter type and of the whole declaration.
    const MAX_TYPE_BYTES: usize = 256;
    const MAX_HEADER_BYTES: usize = 2048;
    /// The decompiler's parameter type on a 64-bit target.
    const GENERIC: &str = "uint64_t";
    const NARROW: &str = "uint32_t";

    /// How one parameter of the symbol is passed.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum Passed {
        /// One integer location holding a pointer or a reference.
        Address,
        /// One integer location holding an integer of at most 64 bits.
        Integer,
    }

    /// One parameter location with the type the symbol gives it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) struct Typed {
        pub spelled: String,
        pub passed: Passed,
        pub implicit_this: bool,
        /// The object parameter of a non-const member function, whose
        /// symbol does not tell it from a static member or a namespace
        /// function, placed because its scope is a class of the image and
        /// the decompiler shows one location more than the symbol lists.
        pub object_from_class_scope: bool,
    }

    /// Classify one parameter type as c++filt spells it, or say why it has
    /// no single integer location.
    pub(super) fn classify(spelled: &str) -> Result<Passed, &'static str> {
        let text = spelled.trim();
        if text.is_empty() || text.len() > MAX_TYPE_BYTES || text.contains(['\n', '\r']) {
            return Err("unprintable_parameter_type");
        }
        if text == "..." {
            return Err("variadic");
        }
        let mut core = text;
        loop {
            let trimmed = core.trim_end();
            let stripped = ["const", "volatile", "restrict", "__restrict"]
                .iter()
                .find_map(|word| {
                    let rest = trimmed.strip_suffix(word)?;
                    // A qualifier is a whole word after a space or a declarator.
                    rest.ends_with([' ', '*', '&']).then_some(rest)
                });
            match stripped {
                Some(rest) => core = rest,
                None => {
                    core = trimmed;
                    break;
                }
            }
        }
        if core.ends_with(['*', '&']) {
            return Ok(Passed::Address);
        }
        if core.ends_with([')', ']']) {
            // A function, member-function or array declarator by value or
            // by a reference this reader does not take apart.
            return Err("unsupported_declarator");
        }
        match core {
            "decltype(nullptr)" => Ok(Passed::Address),
            "bool" | "char" | "signed char" | "unsigned char" | "wchar_t" | "char8_t"
            | "char16_t" | "char32_t" | "short" | "unsigned short" | "int" | "unsigned int"
            | "unsigned" | "long" | "unsigned long" | "long long" | "unsigned long long" => {
                Ok(Passed::Integer)
            }
            "float"
            | "double"
            | "long double"
            | "__float128"
            | "_Float16"
            | "_Float32"
            | "_Float64"
            | "_Float128"
            | "decimal32"
            | "decimal64"
            | "decimal128"
            | "float _Complex"
            | "double _Complex"
            | "long double _Complex" => Err("floating_point_parameter"),
            "__int128" | "unsigned __int128" => Err("wide_integer_parameter"),
            // A class, union, enum or vendor type by value: its size and
            // its locations are not in the symbol.
            _ => Err("by_value_named_type"),
        }
    }

    /// The types of the `shown` parameter locations of the decompiler's
    /// declaration, in order, or why the symbol does not give them.
    #[cfg(test)]
    pub(super) fn parameter_types(
        symbol: &ItaniumSymbol,
        shown: usize,
    ) -> Result<Vec<Typed>, &'static str> {
        parameter_types_in(symbol, shown, |_| false)
    }

    /// [`parameter_types`], where `is_class` says whether a scope names a
    /// class of the image (RTTI or vtables). A non-const member function
    /// mangles as a static member or a namespace-scope function does; when
    /// its scope is a class and the decompiler shows exactly one location
    /// more than the symbol lists, the first is the object.
    pub(super) fn parameter_types_in(
        symbol: &ItaniumSymbol,
        shown: usize,
        is_class: impl Fn(&str) -> bool,
    ) -> Result<Vec<Typed>, &'static str> {
        if symbol.special.is_some() {
            return Err("special_symbol");
        }
        let mut typed = Vec::with_capacity(symbol.params.len() + 1);
        match (&symbol.scope, symbol.is_const, &symbol.structor) {
            (None, _, _) => {}
            // Only a non-static member function is const-qualified or a
            // constructor or destructor: its object comes first.
            (Some(scope), true, _) => typed.push(Typed {
                spelled: format!("{scope} const*"),
                passed: Passed::Address,
                implicit_this: true,
                object_from_class_scope: false,
            }),
            (Some(scope), false, Some(_)) => typed.push(Typed {
                spelled: format!("{scope}*"),
                passed: Passed::Address,
                implicit_this: true,
                object_from_class_scope: false,
            }),
            // A namespace-scope function, a static member function and a
            // non-const member function mangle alike.
            (Some(scope), false, None) if shown == symbol.params.len() + 1 && is_class(scope) => {
                typed.push(Typed {
                    spelled: format!("{scope}*"),
                    passed: Passed::Address,
                    implicit_this: true,
                    object_from_class_scope: true,
                })
            }
            (Some(_), false, None) => return Err("object_parameter_unknown"),
        }
        match &symbol.structor {
            // A unified constructor or destructor (GCC
            // -fdeclone-ctor-dtor) takes the in-charge flag and the VTT
            // after the object.
            Some(demangle::Structor::Constructor(4) | demangle::Structor::Destructor(4)) => {
                for spelled in ["int", "void**"] {
                    typed.push(Typed {
                        spelled: spelled.to_owned(),
                        passed: classify(spelled)?,
                        implicit_this: false,
                        object_from_class_scope: false,
                    });
                }
            }
            // A base-object one takes a VTT after the object when its class
            // has a virtual base, which the symbol does not say: with
            // parameters after it, which location holds which is not known.
            Some(demangle::Structor::Constructor(2) | demangle::Structor::Destructor(2))
                if !symbol.params.is_empty() =>
            {
                return Err("vtt_unknown");
            }
            _ => {}
        }
        for spelled in &symbol.params {
            typed.push(Typed {
                spelled: spelled.trim().to_owned(),
                passed: classify(spelled)?,
                implicit_this: false,
                object_from_class_scope: false,
            });
        }
        if typed
            .iter()
            .any(|parameter| parameter.spelled.len() > MAX_TYPE_BYTES)
        {
            return Err("unprintable_parameter_type");
        }
        if typed.len() != shown {
            // Unused trailing parameters, a hidden result or VTT pointer,
            // or locations the decompiler added: the order is not known.
            return Err("parameter_count_differs");
        }
        Ok(typed)
    }

    /// The decoded symbol a table of the file gives the function itself.
    fn own_symbol(function: &Value) -> Option<ItaniumSymbol> {
        if !function["named_by"]
            .as_array()
            .is_some_and(|tables| !tables.is_empty())
            || !function["name_inferred_from"].is_null()
            || function["import_thunk"] == true
        {
            return None;
        }
        let raw = function["name"].as_str()?;
        // Mach-O symbol tables add one underscore.
        let raw = if raw.starts_with("__Z") {
            &raw[1..]
        } else {
            raw
        };
        raw.starts_with("_Z")
            .then(|| demangle::itanium_symbol(raw))
            .flatten()
    }

    /// Function indexes whose functions with more than one name are known.
    const MAX_CACHED_INDEXES: usize = 4;
    /// Names of one function compared with its own symbol.
    const MAX_NAMES: usize = 64;

    type Shared = HashMap<usize, Vec<String>>;
    /// The [`Shared`] names of recent function indexes, by index ID.
    type SharedCache = Mutex<Vec<(String, Arc<Shared>)>>;

    /// The names of each function of `index` that has more than one (a
    /// linker that folds identical functions gives the one body every
    /// name), built in one pass over the names and kept per index.
    fn shared_names(index: &FunctionIndex) -> Arc<Shared> {
        static CACHE: OnceLock<SharedCache> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
        let id = index.index_id();
        if let Some((_, shared)) = cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .find(|(known, _)| known == id)
        {
            return shared.clone();
        }
        let mut all: HashMap<usize, Vec<String>> = HashMap::new();
        for ordinal in 0..index.name_count() {
            let name = index.name(ordinal);
            let Some(function) = name.function else {
                continue;
            };
            if name.kind != NameKind::Function
                || name.inferred_from.is_some()
                || name.name.is_empty()
            {
                continue;
            }
            let names = all.entry(function).or_default();
            if names.len() <= MAX_NAMES && !names.iter().any(|known| known == name.name) {
                names.push(name.name.to_owned());
            }
        }
        all.retain(|_, names| names.len() > 1);
        let shared = Arc::new(all);
        let mut cache = cache.lock().unwrap_or_else(|error| error.into_inner());
        if cache.len() >= MAX_CACHED_INDEXES {
            cache.remove(0);
        }
        cache.push((id.to_owned(), shared.clone()));
        shared
    }

    /// Whether every name of the function at `entry` declares what
    /// `symbol` does: a member of the same class (or the same plain
    /// function scope) with the same parameters and qualifier. A folded
    /// body runs for each name, so one name's parameter types, `this`
    /// among them, hold only when all agree. `None` when the names are not
    /// known.
    fn every_name_agrees(
        session: &Session<'_>,
        entry: u64,
        symbol: &ItaniumSymbol,
    ) -> Option<bool> {
        let index = session.function_index().ok()?.ok()?;
        let Containing::Inside(function) = index.containing(entry) else {
            return None;
        };
        if function.address != entry {
            return None;
        }
        let shared = shared_names(&index);
        let Some(names) = shared.get(&function.ordinal) else {
            return Some(true);
        };
        if names.len() > MAX_NAMES {
            return Some(false);
        }
        Some(names.iter().all(|name| {
            let raw = if name.starts_with("__Z") {
                &name[1..]
            } else {
                name.as_str()
            };
            raw.starts_with("_Z")
                .then(|| demangle::itanium_symbol(raw))
                .flatten()
                .is_some_and(|other| {
                    other.special.is_none()
                        && other.scope == symbol.scope
                        && other.params == symbol.params
                        && other.is_const == symbol.is_const
                        // The complete and base object variants of one
                        // constructor or destructor (`C1`, `C2`) are
                        // often one body.
                        && other.structor.as_ref().map(std::mem::discriminant)
                            == symbol.structor.as_ref().map(std::mem::discriminant)
                })
        }))
    }

    fn token_text<'a>(line: &'a SourceLine, token: &Token) -> Option<&'a str> {
        let start = usize::try_from(token.start).ok()?;
        line.text
            .get(start..start.checked_add(usize::from(token.len))?)
    }

    /// The declaration line of the function: `uint64_t name(uint64_t a, ...) {`
    /// as the decompiler prints it for a 64-bit target: its return type,
    /// the byte offset after the opening parenthesis, the name of each
    /// parameter location, and what the decompiler's own type of each
    /// location says.
    struct Header<'a> {
        /// Comments before the type (`/*?*/ ` where the code does not
        /// decide the return type), kept as they are.
        lead: &'a str,
        return_type: &'a str,
        open: usize,
        names: Vec<&'a str>,
        stored: Vec<Stored>,
        /// The type of each location as it is printed.
        spelled: Vec<&'a str>,
        /// The registers after them that the decompiler marks as doubtful
        /// parameters, as they are printed (`, /*?*/ uint64_t rcx`).
        doubtful: &'a str,
    }

    /// A parameter type the decompiler prints from the code alone, which
    /// the symbol's type may replace: the width-only integer of the
    /// location (`uint64_t`), a narrower width-only integer the
    /// inferred-types layer gives a location whose reads are narrower
    /// (`uint32_t`, `int32_t`), or a pointer it gives a location the body
    /// dereferences (`uint32_t *`, `struct s_<entry>_<n> *`). A library or
    /// any other type is evidence of its own and leaves the declaration as
    /// it is.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Stored {
        Generic,
        Narrow,
        Pointer,
    }

    fn stored_type(spelled: &str) -> Option<Stored> {
        if spelled == GENERIC {
            return Some(Stored::Generic);
        }
        if matches!(spelled, "uint8_t" | "uint16_t" | "uint32_t" | "int32_t") {
            return Some(Stored::Narrow);
        }
        let pointee = spelled.strip_suffix('*')?.trim_end_matches('*').trim_end();
        let width_only = matches!(pointee, "uint8_t" | "uint16_t" | "uint32_t" | "uint64_t");
        let inferred_struct = pointee.strip_prefix("struct s_").is_some_and(|tag| {
            !tag.is_empty()
                && tag
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() || byte == b'_')
        });
        (width_only || inferred_struct).then_some(Stored::Pointer)
    }

    fn header<'a>(line: &'a SourceLine, entry: u64) -> Option<Header<'a>> {
        let [first, function, params @ ..] = line.tokens.as_slice() else {
            return None;
        };
        let lead = line.text.get(..usize::try_from(first.start).ok()?)?;
        if first.kind != TokenKind::Type
            || !crate::classes::fields::only_comments(lead)
            || function.kind != TokenKind::Function
            || function.entity != Some(EntityRef::Address { address: entry })
            || !line.call_sites.is_empty()
        {
            return None;
        }
        let return_type = token_text(line, first)?;
        let name = token_text(line, function)?;
        let mut names = Vec::with_capacity(params.len());
        let mut stored = Vec::with_capacity(params.len());
        let mut types = Vec::with_capacity(params.len());
        let prefix = format!("{lead}{return_type} {name}(");
        let open = prefix.len();
        if line.text.get(..open)? != prefix {
            return None;
        }
        let mut at = open;
        let mut settled = None;
        for (index, token) in params.iter().enumerate() {
            if token.kind != TokenKind::Param {
                return None;
            }
            let start = usize::try_from(token.start).ok()?;
            let mut before = line.text.get(at..start)?;
            if index > 0 {
                before = before.strip_prefix(", ")?;
            }
            if before.starts_with(super::DOUBTFUL) {
                settled.get_or_insert(at);
                at = start.checked_add(token_text(line, token)?.len())?;
                continue;
            }
            if settled.is_some() {
                return None;
            }
            // `uint64_t a` and `uint32_t *a`.
            let spelled = match before.strip_suffix(' ') {
                Some(spelled) if !spelled.ends_with('*') => spelled,
                Some(_) => return None,
                None if before.ends_with('*') => before,
                None => return None,
            };
            stored.push(stored_type(spelled)?);
            types.push(spelled);
            let name = token_text(line, token)?;
            names.push(name);
            at = start.checked_add(name.len())?;
        }
        (line.text.get(at..)? == ") {").then_some(Header {
            lead,
            return_type,
            open,
            names,
            stored,
            spelled: types,
            doubtful: settled
                .and_then(|from| line.text.get(from..at))
                .unwrap_or(""),
        })
    }

    /// Whether the body uses the parameter `name` as an address: the
    /// operand of a dereference, or the base of a dereferenced sum.
    pub(super) fn dereferenced(lines: &[SourceLine], name: &str) -> bool {
        lines.iter().any(|line| {
            line.tokens.iter().any(|token| {
                token.kind == TokenKind::Param
                    && token_text(line, token) == Some(name)
                    && usize::try_from(token.start)
                        .ok()
                        .and_then(|start| line.text.get(..start))
                        .is_some_and(|before| before.ends_with("*)") || before.ends_with("*)("))
            })
        })
    }

    /// The words of `text` outside brackets, string literals and comments.
    /// `None` when the brackets do not balance.
    fn top_level_words(text: &str) -> Option<Vec<&str>> {
        let bytes = text.as_bytes();
        let mut words = Vec::new();
        let mut depth = 0usize;
        let mut start = None;
        let mut at = 0;
        while at < bytes.len() {
            let byte = bytes[at];
            if byte == b'"' || byte == b'\'' {
                start.get_or_insert(at);
                at += 1;
                loop {
                    match bytes.get(at)? {
                        b'\\' => at += 2,
                        other if *other == byte => break,
                        _ => at += 1,
                    }
                }
                at += 1;
                continue;
            }
            if bytes[at..].starts_with(b"/*") {
                // A comment is no part of the expression.
                let end = text[at + 2..].find("*/")? + at + 4;
                if depth == 0
                    && let Some(from) = start.take()
                {
                    words.push(&text[from..at]);
                }
                at = end;
                continue;
            }
            match byte {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth = depth.checked_sub(1)?,
                _ => {}
            }
            if depth == 0 && byte == b' ' {
                if let Some(from) = start.take() {
                    words.push(&text[from..at]);
                }
            } else {
                start.get_or_insert(at);
            }
            at += 1;
        }
        if depth != 0 {
            return None;
        }
        if let Some(from) = start {
            words.push(&text[from..]);
        }
        Some(words)
    }

    /// What one returned expression says about the width of the result.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum Returned {
        /// A 32-bit value extended with zeroes.
        ZeroExtended32,
        /// A constant that fits 32 bits: consistent with either width.
        SmallConstant,
        /// Anything else.
        Unknown,
    }

    fn is_32_bit_operand(word: &str) -> bool {
        word.starts_with("(uint32_t)") || word.starts_with("*(uint32_t*)")
    }

    /// An operand narrower than `int`, which arithmetic converts to it.
    fn is_narrow_operand(word: &str) -> bool {
        ["(int8_t)", "(int16_t)", "(uint8_t)", "(uint16_t)"]
            .iter()
            .any(|cast| word.starts_with(cast))
    }

    /// Arithmetic whose first operand is narrower than `int`: `uint32_t`
    /// where another operand is one and the rest are no wider, since C
    /// converts every operand to the widest. A shift has the type of its
    /// left operand alone and is not read here.
    fn converted_arithmetic(words: &[&str], narrow: &[&str]) -> Returned {
        let unsigned = |word: &str| narrow.contains(&word) || is_32_bit_operand(word);
        let operators = words.len() % 2 == 1
            && words
                .iter()
                .skip(1)
                .step_by(2)
                .all(|operator| matches!(*operator, "+" | "-" | "*" | "&" | "|" | "^"));
        let mut operands = words.iter().step_by(2);
        let fits = operands
            .clone()
            .all(|word| unsigned(word) || is_narrow_operand(word));
        if operators && fits && operands.any(|word| unsigned(word)) {
            Returned::ZeroExtended32
        } else {
            Returned::Unknown
        }
    }

    /// Read the expression of one `return`. The decompiler prints a zero
    /// extension as a `(uint64_t)` cast of one operand, and the operands of
    /// an arithmetic or bitwise operator have the operator's width.
    pub(super) fn returned(expression: &str) -> Returned {
        returned_with(expression, &[])
    }

    /// [`returned`], where `narrow` are the names the text declares
    /// `uint32_t` (a parameter or a local of the inferred-types layer):
    /// arithmetic whose every operand is such a name, a 32-bit cast or
    /// load, or a constant that fits is a 32-bit value. C computes it at
    /// that width and the return extends it with zeroes; one operand of
    /// any other width would make the whole wider (the exact-casts layer
    /// leaves out the casts C makes implicit).
    pub(super) fn returned_with(expression: &str, narrow: &[&str]) -> Returned {
        let expression = expression.trim();
        if !narrow.is_empty()
            && let Some(words) = top_level_words(expression)
            && words.first().is_some_and(|first| narrow.contains(first))
        {
            return narrow_arithmetic(&words, narrow);
        }
        if let Some(words) = top_level_words(expression)
            && words.len() > 1
            && words.first().is_some_and(|first| is_narrow_operand(first))
        {
            return converted_arithmetic(&words, narrow);
        }
        // A byte or a word written over what the register held (`sete al`):
        // the result is that narrow part, and the rest is not a value.
        if expression.contains("& 0xffffffffffffff00")
            || expression.contains("& 0xffffffffffff0000")
        {
            return Returned::Unknown;
        }
        let constant = match expression.strip_prefix("0x") {
            Some(digits) => u64::from_str_radix(digits, 16).ok(),
            None => expression.parse::<u64>().ok(),
        };
        if let Some(constant) = constant {
            return if constant <= u64::from(u32::MAX) {
                Returned::SmallConstant
            } else {
                Returned::Unknown
            };
        }
        let Some(operand) = expression.strip_prefix("(uint64_t)") else {
            // The readable-text layer prints a returned 32-bit value without
            // the cast of its zero extension (C makes it). A 64-bit value is
            // never printed starting with a 32-bit operand, so one that does
            // is a 32-bit value: alone, or the first operand of arithmetic
            // at that width.
            let Some(words) = top_level_words(expression) else {
                return Returned::Unknown;
            };
            return match words.as_slice() {
                [only] if only.len() == expression.len() => {
                    let cut = only
                        .strip_prefix("(uint32_t)")
                        .is_some_and(|inner| !inner.is_empty());
                    if cut || only.starts_with("*(uint32_t*)") {
                        Returned::ZeroExtended32
                    } else {
                        Returned::Unknown
                    }
                }
                _ => thirty_two_bit_arithmetic(&words),
            };
        };
        // The cast applies to exactly one operand, which is the whole rest.
        let Some(words) = top_level_words(operand) else {
            return Returned::Unknown;
        };
        if words.len() != 1 || words[0].len() != operand.len() {
            return Returned::Unknown;
        }
        if let Some(inner) = operand.strip_prefix("(uint32_t)") {
            // `(uint64_t)(uint32_t)x`: a truncation, extended.
            return if inner.is_empty() {
                Returned::Unknown
            } else {
                Returned::ZeroExtended32
            };
        }
        if operand.starts_with("*(uint32_t*)") {
            return Returned::ZeroExtended32;
        }
        let Some(inner) = operand
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
        else {
            return Returned::Unknown;
        };
        let Some(words) = top_level_words(inner) else {
            return Returned::Unknown;
        };
        thirty_two_bit_arithmetic(&words)
    }

    /// operand (operator operand)*, the first operand 32 bits wide and no
    /// comparison, logical operator or conditional at this level.
    /// `words` (a declared 32-bit name first) as a 32-bit value: every
    /// operand 32 bits wide or a constant that fits, every operator
    /// arithmetic or bitwise.
    fn narrow_arithmetic(words: &[&str], narrow: &[&str]) -> Returned {
        if words.len() % 2 == 0 {
            return Returned::Unknown;
        }
        let operators = words.iter().skip(1).step_by(2).all(|operator| {
            matches!(
                *operator,
                "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "<<" | ">>"
            )
        });
        let operands = words.iter().step_by(2).all(|operand| {
            narrow.contains(operand)
                || is_32_bit_operand(operand)
                || returned(operand) == Returned::SmallConstant
        });
        if operators && operands {
            Returned::ZeroExtended32
        } else {
            Returned::Unknown
        }
    }

    /// The names the text declares `uint32_t`: parameters of the
    /// declaration and locals (`uint32_t v1 = ...;`, `uint32_t a, b;`).
    fn narrow_names(lines: &[SourceLine]) -> Vec<&str> {
        let identifier = |text: &str| {
            text.bytes()
                .next()
                .is_some_and(|byte| !byte.is_ascii_digit())
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        };
        let mut names = Vec::new();
        for line in lines {
            let text = line.text.trim();
            if !line.text.starts_with(' ') && text.ends_with(") {") {
                // The declaration: `T name(uint32_t a, uint64_t b) {`.
                let Some(open) = text.find('(') else {
                    continue;
                };
                let inner = &text[open + 1..text.len() - 3];
                names.extend(
                    inner
                        .split(", ")
                        .filter_map(|parameter| parameter.strip_prefix("uint32_t "))
                        .filter(|name| identifier(name)),
                );
                continue;
            }
            let Some(rest) = text.strip_prefix("uint32_t ") else {
                continue;
            };
            match rest.split_once(" = ") {
                Some((name, _)) if identifier(name) => names.push(name),
                Some(_) => {}
                None => {
                    if let Some(list) = rest.strip_suffix(';') {
                        names.extend(list.split(", ").filter(|name| identifier(name)));
                    }
                }
            }
        }
        names
    }

    fn thirty_two_bit_arithmetic(words: &[&str]) -> Returned {
        if words.len() % 2 == 0 || !is_32_bit_operand(words[0]) {
            return Returned::Unknown;
        }
        let arithmetic = words.iter().skip(1).step_by(2).all(|operator| {
            matches!(
                *operator,
                "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "<<" | ">>"
            )
        });
        let operands = words.iter().step_by(2).all(|operand| {
            !operand.is_empty()
                && !matches!(
                    *operand,
                    "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "<<" | ">>" | "?" | ":"
                )
        });
        if arithmetic && operands {
            Returned::ZeroExtended32
        } else {
            Returned::Unknown
        }
    }

    /// Whether some return gives back one of the parameter locations
    /// `names` as it came in.
    pub(super) fn returns_location(lines: &[SourceLine], names: &[&str]) -> bool {
        lines.iter().any(|line| {
            line.tokens.iter().any(|token| {
                token.kind == TokenKind::Keyword
                    && token_text(line, token) == Some("return")
                    && line
                        .text
                        .get(token.start as usize + usize::from(token.len)..)
                        .map(|rest| uncast(rest.split(';').next().unwrap_or(rest).trim()))
                        .is_some_and(|expression| names.contains(&expression))
            })
        })
    }

    /// `expression` without the casts in front of it: `(uint64_t)rdi` is
    /// `rdi`. A parenthesised group that is not a type is kept.
    fn uncast(mut expression: &str) -> &str {
        while let Some(rest) = expression.strip_prefix('(')
            && let Some(close) = rest.find(')')
            && rest[..close].bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b' ' | b'*' | b':')
            })
            && !rest[close + 1..].trim().is_empty()
        {
            expression = rest[close + 1..].trim_start();
        }
        expression
    }

    /// Whether the return-types layer declared the function `void` because
    /// its callers ignore the result: what it left in RAX is then not in
    /// the text.
    fn result_unread_by_callers(
        session: &Session<'_>,
        answer: &Value,
        entry: u64,
        artifact: &str,
    ) -> bool {
        let types: Option<crate::decompile::library_types::LibraryTypes> =
            match answer["decompilation"].get("library_types") {
                Some(value) => serde_json::from_value(value.clone()).ok(),
                None => crate::decomp_store::read_decompilation_page(
                    session.root,
                    session.binary_id,
                    entry,
                    artifact,
                    0,
                    1,
                )
                .ok()
                .and_then(|page| page.artifact.library_types),
            };
        types
            .and_then(|types| types.returns)
            .is_some_and(|returns| returns.source == "callers")
    }

    /// Whether every return of the function leaves a 32-bit value extended
    /// with zeroes (or a constant that fits), and at least one return shows
    /// the extension. A tail call, a bare `return`, a symbolic transfer or
    /// a `return` this reader cannot find the expression of answers no.
    pub(super) fn returns_zero_extended_32(lines: &[SourceLine]) -> bool {
        let narrow = narrow_names(lines);
        let mut proven = false;
        for line in lines {
            let mut keywords = 0usize;
            for token in &line.tokens {
                let Some(text) = token_text(line, token) else {
                    return false;
                };
                match text {
                    "return" if token.kind == TokenKind::Keyword => {
                        keywords += 1;
                        let end = token.start as usize + usize::from(token.len);
                        let Some(expression) = line
                            .text
                            .get(end..)
                            .and_then(|rest| rest.strip_suffix(';'))
                            .filter(|rest| rest.starts_with(' ') && !rest.contains(';'))
                        else {
                            return false;
                        };
                        match returned_with(expression, &narrow) {
                            Returned::ZeroExtended32 => proven = true,
                            Returned::SmallConstant => {}
                            Returned::Unknown => return false,
                        }
                    }
                    "__return_to" | "__jump_indirect" => return false,
                    _ => {}
                }
            }
            // A `return` the tokens do not account for.
            let spelled = line
                .text
                .match_indices("return")
                .filter(|(at, _)| {
                    let before = line.text[..*at].bytes().next_back();
                    let after = line.text[at + 6..].bytes().next();
                    let word = |byte: Option<u8>| {
                        byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                    };
                    !word(before) && !word(after)
                })
                .count();
            if spelled != keywords {
                return false;
            }
        }
        proven
    }

    /// Every stored line of the function: the returned lines when they are
    /// the whole text, otherwise read from the store.
    fn whole_function<'a>(
        session: &Session<'_>,
        answer: &Value,
        entry: u64,
        artifact: &str,
        lines: &'a [SourceLine],
    ) -> Option<std::borrow::Cow<'a, [SourceLine]>> {
        if answer["decompilation"]["coverage"]["output_limited"] == true {
            return None;
        }
        let count = usize::try_from(answer["decompilation"]["line_count"].as_u64()?).ok()?;
        if count == lines.len() {
            return Some(std::borrow::Cow::Borrowed(lines));
        }
        if count > MAX_BODY_LINES {
            return None;
        }
        let all = crate::onecall::answer_lines(
            session.root,
            session.binary_id,
            Some(session),
            entry,
            artifact,
            0,
            count,
        )
        .ok()?;
        (all.len() == count).then(|| std::borrow::Cow::Owned(all.to_vec()))
    }

    /// Type the declaration among `lines` (the first lines of the function)
    /// in `texts`, and describe what was done.
    pub(super) fn apply(
        session: &Session<'_>,
        answer: &Value,
        entry: u64,
        artifact: &str,
        lines: &[SourceLine],
        texts: &mut [String],
        changed: &mut BTreeSet<usize>,
    ) -> Option<Value> {
        let symbol = own_symbol(&answer["function"])?;
        if !every_name_agrees(session, entry, &symbol)? {
            return None;
        }
        let (position, line, header) = lines
            .iter()
            .enumerate()
            .take(MAX_HEADER_LINE)
            .find_map(|(position, line)| Some((position, line, header(line, entry)?)))?;
        if !matches!(header.return_type, GENERIC | "void" | "auto") {
            return None;
        }
        // Precedence, one rule for every source of a saved signature
        // (declared, debug_info, imported): a declaration the annotation
        // layer already rewrote (a saved signature's prototype, its
        // parameter names, a function name) is left as it is, and the
        // symbol's types are written only onto the stored declaration.
        // The symbol is still reported when the function has a saved
        // signature, compared with it, so neither source is dropped and a
        // disagreement is stated instead of hidden.
        let annotated = texts.get(position)? != &line.text;
        let saved = saved_signature(session, entry);
        if annotated && saved.is_none() {
            // A renamed function without a saved signature: as before.
            return None;
        }
        let placed = place(session, answer, entry, artifact, lines, &symbol, &header);
        let (typed, narrow) = match placed {
            Ok(placed) => placed,
            Err(reason) => {
                // Without a saved signature nothing is said, as before.
                let saved = saved?;
                return Some(json!({
                    "basis": "mangled_symbol",
                    "symbol": symbol.text,
                    "placed": false,
                    "reason": reason,
                    "declaration": if annotated { LEFT } else { "stored" },
                    "saved_signature": {
                        "source": saved.source,
                        "comparison": "not_compared",
                    },
                    "precedence_note": PRECEDENCE,
                }));
            }
        };
        if !annotated {
            // A page of a longer function shows other lines than its
            // declaration does, so the body stays as it is stored and so do
            // the types it is spelled for, with the symbol's beside them; so
            // for a parameter the body writes, and for one whose members the
            // body names by a structure of its own.
            let whole = answer["offset"] == 0 && answer["next_offset"].is_null();
            // The routines after it (landing pads) name registers, not the
            // parameters.
            let end = lines[position + 1..]
                .iter()
                .position(|line| line.text == "}")
                .map_or(lines.len(), |end| position + 1 + end);
            let params: Vec<declared::Param> = typed
                .iter()
                .zip(&header.names)
                .zip(&header.spelled)
                .map(|((parameter, name), stored)| declared::Param {
                    name: (*name).to_owned(),
                    stored: (*stored).to_owned(),
                    declared: parameter.spelled.clone(),
                })
                .collect();
            let (typing, kept): (Vec<_>, Vec<_>) = params.iter().cloned().partition(|param| {
                whole
                    && !param.stored.starts_with("struct ")
                    && declared::only_read(
                        lines[position + 1..end]
                            .iter()
                            .map(|line| line.text.as_str()),
                        &param.name,
                    )
            });
            let mut text = String::with_capacity(line.text.len() + 32);
            text.push_str(header.lead);
            text.push_str(if narrow { NARROW } else { header.return_type });
            text.push_str(
                line.text
                    .get(header.lead.len() + header.return_type.len()..header.open)?,
            );
            for (index, (parameter, name)) in typed.iter().zip(&header.names).enumerate() {
                if index > 0 {
                    text.push_str(", ");
                }
                let kept = kept.iter().find(|param| param.name == **name);
                let shown = kept.map_or(&parameter.spelled, |param| &param.stored);
                text.push_str(shown);
                if kept.is_none() || !shown.ends_with('*') {
                    text.push(' ');
                }
                text.push_str(name);
                if kept.is_some() {
                    text.push_str(&format!(" /* {} */", parameter.spelled));
                }
            }
            text.push_str(header.doubtful);
            text.push_str(") {");
            if text.len() > MAX_HEADER_BYTES {
                return None;
            }
            texts[position] = text;
            changed.insert(position);
            // Windows passes the first argument in RCX and has a `long` of
            // 32 bits.
            let long = if header.names.first() == Some(&"rcx") {
                4
            } else {
                8
            };
            for (at, line) in lines.iter().enumerate().take(end).skip(position + 1) {
                let taken = |place: usize| {
                    (texts[at] == line.text)
                        .then(|| taken_as(session, line, place))
                        .flatten()
                };
                let low = |place: usize| {
                    texts[at] == line.text
                        && (line.tokens.iter()).any(|token| {
                            token.start as usize == place && token.reads_low_register()
                        })
                };
                if let Some(text) = declared::respell(&texts[at], &typing, long, taken, low) {
                    texts[at] = text;
                    changed.insert(at);
                }
            }
        }
        let parameters: Vec<Value> = typed
            .iter()
            .zip(&header.names)
            .enumerate()
            .map(|(index, (parameter, name))| {
                let mut row = json!({
                    "parameter": index + 1,
                    "location": name,
                    "type": parameter.spelled,
                });
                if parameter.implicit_this {
                    row["implicit_object"] = json!(true);
                }
                if parameter.object_from_class_scope {
                    row["object_basis"] = json!("scope_is_a_class_and_one_more_location");
                }
                row
            })
            .collect();
        let mut value = json!({
            "basis": "mangled_symbol",
            "symbol": symbol.text,
            "parameters": parameters,
            "inferred_placement": true,
            // `void` and `auto` are the decompiler's own reading of the
            // returns, as they are without this layer; a value's type is
            // not in the symbol.
            "return_type": if narrow {
                json!({
                    "type": NARROW,
                    "basis": "every_return_zero_extends_32_bits",
                    "signedness": "unresolved",
                })
            } else if header.return_type == GENERIC {
                json!("unresolved")
            } else {
                json!("not_typed_by_symbol")
            },
        });
        // Only a function with a saved signature gets these fields, so
        // every other answer keeps its bytes.
        if let Some(saved) = saved {
            value["declaration"] = json!(if annotated { LEFT } else { "symbol_types" });
            value["saved_signature"] = saved.compared(&typed);
            value["precedence_note"] = json!(PRECEDENCE);
        }
        Some(value)
    }

    /// `declaration` when the annotation layer rewrote the line first.
    const LEFT: &str = "left_to_saved_types_and_annotations";

    const PRECEDENCE: &str = "This function has a saved signature (types.signature gives its \
        source: declared, debug_info or imported) and a mangled symbol of its own. The \
        declaration line shows the saved signature, its parameter names or an annotated name \
        whenever one of them rewrote the line (declaration: \
        left_to_saved_types_and_annotations); the symbol's types are written only onto a line \
        nothing else rewrote (declaration: symbol_types). saved_signature compares the two \
        parameter lists by spelling, without resolving typedefs: same, qualifiers_differ, \
        different or parameter_count_differs; conflict: true means they disagree. The symbol's \
        types are metadata of the file and their placement is inferred; the saved signature \
        was stated by its source and not checked against the symbol or the code.";

    /// The symbol's types on the stored declaration's locations and whether
    /// every return shows a zero-extended 32-bit value, or why the types
    /// are not placed.
    fn place(
        session: &Session<'_>,
        answer: &Value,
        entry: u64,
        artifact: &str,
        lines: &[SourceLine],
        symbol: &ItaniumSymbol,
        header: &Header<'_>,
    ) -> Result<(Vec<Typed>, bool), &'static str> {
        let shown = header.names.len();
        // The registers the symbol allows end before a doubtful one, however
        // many of them the function takes: their number does not tell a
        // static member from one with an object. Where the symbol does
        // (`const`, a constructor), the object is the class layer's.
        if !header.doubtful.is_empty() && symbol.scope.is_some() {
            return Err("object_parameter_unknown");
        }
        let ambiguous = symbol.scope.is_some()
            && !symbol.is_const
            && symbol.structor.is_none()
            && shown == symbol.params.len() + 1;
        let model = if ambiguous {
            super::super::tools::prepared(session, false)
                .ok()
                .and_then(Result::ok)
                .map(|(_, model)| model)
        } else {
            None
        };
        let typed = parameter_types_in(symbol, shown, |scope| {
            model
                .as_ref()
                .is_some_and(|model| model.class(scope).is_some())
        })?;
        let body = whole_function(session, answer, entry, artifact, lines)
            .ok_or("function_text_not_read")?;
        // The symbol says integer where the code reads memory through the
        // location: the placement is wrong (a hidden result pointer, say).
        // A location the decompiler types as a pointer is one it saw
        // dereferenced.
        if typed
            .iter()
            .zip(&header.names)
            .zip(&header.stored)
            .any(|((parameter, name), stored)| {
                parameter.passed == Passed::Integer
                    && (*stored == Stored::Pointer || dereferenced(&body, name))
            })
        {
            return Err("integer_parameter_dereferenced");
        }
        // A location whose reads are all narrower than a pointer does not
        // show the address the symbol says it holds.
        if typed.iter().zip(&header.stored).any(|(parameter, stored)| {
            parameter.passed == Passed::Address && *stored == Stored::Narrow
        }) {
            return Err("address_parameter_read_narrower");
        }
        // A function that returns a class in memory returns the hidden
        // pointer it was given, and the symbol does not say which functions
        // do. One that returns its first location unchanged, which is where
        // that pointer is passed, may be such a function with as many
        // locations as the symbol has parameters by accident
        // (`std::string::get_allocator() const` reads no object).
        if returns_location(&body, &header.names[..header.names.len().min(1)]) {
            return Err("returns_a_parameter_location");
        }
        // The same holds for a function declared `void` because no caller
        // reads its result: the return the text no longer shows may have
        // been the location the class scope would make the object.
        if typed
            .first()
            .is_some_and(|first| first.object_from_class_scope)
            && result_unread_by_callers(session, answer, entry, artifact)
        {
            return Err("result_unread_by_callers");
        }
        let narrow = header.return_type == GENERIC && returns_zero_extended_32(&body);
        if typed.is_empty() && !narrow {
            return Err("symbol_states_no_parameter");
        }
        Ok((typed, narrow))
    }

    /// The type of the parameter that the whole argument at `place` of `line`
    /// goes to, where the callee's own symbol states it.
    fn taken_as(session: &Session<'_>, line: &SourceLine, place: usize) -> Option<String> {
        line.tokens.iter().find_map(|token| {
            if !matches!(token.kind, TokenKind::Function | TokenKind::Import) {
                return None;
            }
            let after = usize::try_from(token.start).ok()? + usize::from(token.len);
            let spans = crate::types::present::call_arguments(&line.text, after)?;
            let index = spans.iter().position(|&(from, to)| {
                let argument = line.text.get(from..to).unwrap_or("");
                let start = to - argument.trim_start().len();
                start == place
                    && argument
                        .trim()
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric())
            })?;
            let symbol = callee_symbol(session, line, token)?;
            // A hidden result pointer or a left-over register changes the
            // count, and a member function that is not const reads as a
            // static one: only a count that leaves one reading places the
            // argument.
            let object = symbol.is_const || symbol.structor.is_some();
            let lead = match (&symbol.scope, object) {
                (None, _) => 0,
                (Some(_), true) => 1,
                (Some(_), false) => return None,
            };
            if spans.len() != symbol.params.len() + lead {
                return None;
            }
            symbol.params.get(index.checked_sub(lead)?).cloned()
        })
    }

    /// The decoded symbol of the function `token` names as a callee.
    fn callee_symbol(
        session: &Session<'_>,
        line: &SourceLine,
        token: &Token,
    ) -> Option<ItaniumSymbol> {
        let decoded = |name: &str| {
            let name = name.split('@').next()?;
            name.starts_with("_Z")
                .then(|| demangle::itanium_symbol(name))
                .flatten()
        };
        if let Some(symbol) = decoded(token_text(line, token)?) {
            return Some(symbol);
        }
        let Some(EntityRef::Address { address }) = token.entity else {
            return None;
        };
        let index = session.function_index().ok()?.ok()?;
        if let Some(function) = index.at_entry(address) {
            let name = index.function_name(&function)?;
            let symbol = decoded(name.name).filter(|_| name.inferred_from.is_none())?;
            return every_name_agrees(session, address, &symbol)?.then_some(symbol);
        }
        decoded(index.import_at(address)?.name)
    }

    /// The signature saved for a function (`type.function_signature`).
    struct Saved {
        source: String,
        /// Parameter types as zword's C printer spells them.
        params: Vec<String>,
    }

    fn saved_signature(session: &Session<'_>, entry: u64) -> Option<Saved> {
        let set = crate::annotations::load(session.root, session.binary_id).ok()?;
        let saved = set.get(store::SIGNATURE, &crate::annotations::address_key(entry))?;
        let signature = store::signature_from_json(&store::unpack(&saved.value)).ok()?;
        Some(Saved {
            source: saved.value["source"]
                .as_str()
                .unwrap_or(store::DECLARED)
                .to_owned(),
            params: signature
                .params
                .iter()
                .take(64)
                .map(|(_, ty)| store::cut(&c::render(ty, ""), MAX_TYPE_BYTES))
                .collect(),
        })
    }

    const QUALIFIERS: [&str; 4] = ["const", "volatile", "restrict", "__restrict"];

    /// A type spelling without its spacing, elaborated-type keywords and
    /// qualifier order (`const Animal *` and `Animal const*` are one key);
    /// without its qualifiers too when `qualified` is false.
    pub(super) fn spelling_key(spelled: &str, qualified: bool) -> String {
        let mut tokens: Vec<&str> = Vec::new();
        for word in spelled.split_whitespace() {
            let mut rest = word;
            while let Some(at) = rest.find(['*', '&']) {
                if at > 0 {
                    tokens.push(&rest[..at]);
                }
                tokens.push(&rest[at..at + 1]);
                rest = &rest[at + 1..];
            }
            if !rest.is_empty() {
                tokens.push(rest);
            }
        }
        tokens.retain(|token| !matches!(*token, "struct" | "class" | "union" | "enum"));
        if !qualified {
            tokens.retain(|token| !QUALIFIERS.contains(token));
            return tokens.join(" ");
        }
        // Leading qualifiers belong to the base type: put them after it.
        let leading = tokens
            .iter()
            .take_while(|token| QUALIFIERS.contains(token))
            .count();
        if leading > 0 && leading < tokens.len() {
            let base_end = tokens
                .iter()
                .position(|token| matches!(*token, "*" | "&"))
                .unwrap_or(tokens.len());
            tokens[..base_end].rotate_left(leading);
        }
        // Qualifiers of one level in one order.
        let mut start = 0;
        while start < tokens.len() {
            let run = tokens[start..]
                .iter()
                .take_while(|token| QUALIFIERS.contains(token))
                .count();
            tokens[start..start + run].sort_unstable();
            start += run.max(1);
        }
        tokens.join(" ")
    }

    impl Saved {
        /// The reply's comparison of the saved parameter types with the
        /// symbol's, by spelling.
        fn compared(&self, typed: &[Typed]) -> Value {
            if self.params.len() != typed.len() {
                return json!({
                    "source": self.source,
                    "comparison": "parameter_count_differs",
                    "conflict": true,
                    "compared_by": "spelling",
                    "symbol_parameters": typed.len(),
                    "saved_parameters": self.params.len(),
                });
            }
            let mut worst = "same";
            let rows: Vec<Value> = typed
                .iter()
                .zip(&self.params)
                .enumerate()
                .map(|(index, (symbol, saved))| {
                    let comparison = if spelling_key(&symbol.spelled, true)
                        == spelling_key(saved, true)
                    {
                        "same"
                    } else if spelling_key(&symbol.spelled, false) == spelling_key(saved, false) {
                        "qualifiers_differ"
                    } else {
                        "different"
                    };
                    if comparison == "different" || worst == "same" {
                        worst = comparison;
                    }
                    json!({
                        "parameter": index + 1,
                        "symbol": symbol.spelled,
                        "saved": saved,
                        "comparison": comparison,
                    })
                })
                .collect();
            json!({
                "source": self.source,
                "comparison": worst,
                "conflict": worst == "different",
                "compared_by": "spelling",
                "parameters": rows,
            })
        }
    }
}

/// Records this process read or computed, by key.
const MAX_CACHED_RECORDS: usize = 256;
/// Lines of a function read for its slot-function names.
const MAX_RECORD_LINES: usize = 1 << 20;

fn records() -> &'static Mutex<Vec<(String, Arc<CallsRecord>)>> {
    static RECORDS: OnceLock<Mutex<Vec<(String, Arc<CallsRecord>)>>> = OnceLock::new();
    RECORDS.get_or_init(Default::default)
}

/// The virtual calls of the function at `entry` as the answers show them:
/// read from this process's records or the store's, or resolved from the
/// class model and the function's data flow (and stored). `artifacts` are
/// the function's decompilation and graph artifact IDs when the caller
/// has them. `None` when the function cannot be analysed.
fn calls_record(
    session: &Session<'_>,
    entry: u64,
    artifacts: Option<(&str, &str)>,
) -> Option<Arc<CallsRecord>> {
    // The key names the function index by its file, so a stored record is
    // found without loading the index.
    let index_state = persist::index_state(session.root, session.binary_id);
    let (decompilation, graph) = match artifacts {
        Some((decompilation, graph)) => (decompilation.to_owned(), graph.to_owned()),
        None => {
            let quick = stored_decompilation(session, entry)?;
            (
                quick.decompilation.artifact.artifact_id.clone(),
                quick.graph.artifact_id.clone(),
            )
        }
    };
    let applied = virtual_calls::applied_parameter_types(session, entry);
    let applied_text = serde_json::to_string(&applied).ok()?;
    let key = CallsKey {
        binary_id: session.binary_id,
        index_id: &index_state,
        // The model is always built with the reference index.
        refs_state: crate::quick_refs::QUICK_REFS_PROFILE,
        entry,
        decompilation: &decompilation,
        graph: &graph,
        applied: &applied_text,
    }
    .digest();
    // A record holds while an answer reads the graphs its parameter
    // classes were read from.
    let holds = |entry| super::propagate::graph_of(session, entry);
    let known = records()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .find(|(known, _)| *known == key)
        .map(|(_, record)| record.clone());
    if let Some(record) = known
        && record.inputs_hold(holds)
    {
        return Some(record);
    }
    let record = match persist::load_calls(session.root, session.binary_id, &key) {
        Ok(Some(record)) if record.inputs_hold(holds) => Arc::new(record),
        _ => {
            let record = Arc::new(compute_record(session, entry, &decompilation, &graph)?);
            session.calls_stored.set(session.calls_stored.get() + 1);
            // A store that cannot be written still gets its answer.
            let _ = persist::save_calls(session.root, session.binary_id, &key, &record);
            record
        }
    };
    let mut cache = records().lock().unwrap_or_else(|error| error.into_inner());
    cache.retain(|(known, _)| *known != key);
    if cache.len() >= MAX_CACHED_RECORDS {
        cache.remove(0);
    }
    cache.push((key, record.clone()));
    Some(record)
}

/// The stored decompilation of the function at `entry` (made when absent).
fn stored_decompilation(
    session: &Session<'_>,
    entry: u64,
) -> Option<crate::lookup::QuickDecompilation> {
    // The session's image: what an image computes on first use is computed
    // once for all the functions an answer reads.
    let (outcome, _) =
        crate::lookup::decompile_at_keeping(session.root, session.binary_id, entry, 1, || {
            Ok(match session.image()? {
                Ok((_, image)) => Ok(Arc::clone(image)),
                Err(message) => Err(message.clone()),
            })
        })
        .ok()?;
    match outcome {
        crate::lookup::QuickOutcome::Decompiled(quick) => Some(*quick),
        crate::lookup::QuickOutcome::Unsupported { .. } => None,
    }
}

/// The record of the function at `entry` from its stored decompilation and
/// graph (artifact IDs), the ones its key names.
fn compute_record(
    session: &Session<'_>,
    entry: u64,
    decompilation: &str,
    graph: &str,
) -> Option<CallsRecord> {
    let (index, model) = super::tools::prepared(session, false).ok()?.ok()?;
    if model.is_empty() {
        return Some(CallsRecord {
            empty_model: true,
            ..CallsRecord::default()
        });
    }
    let resolution = virtual_calls::resolve(session, &index, &model, entry, graph)
        .ok()?
        .ok()?;
    let calls = resolution
        .calls
        .iter()
        .map(|call| {
            let (name, _) = call_name(&model, &index, call);
            RecordedCall {
                site: call.site,
                slot: call.slot,
                name,
                target: match call.target {
                    Some(SlotTarget::Code(function)) => Some(function),
                    _ => None,
                },
                row: call_row(&model, &index, call),
                line: None,
                copies: Vec::new(),
            }
        })
        .collect::<Vec<_>>();
    // Names of the slot functions the tables do not name that the
    // function's pseudocode calls.
    let mut slot_names = BTreeMap::new();
    // The stored text, to place the calls of lines without call-site
    // evidence.
    let mut stored_text = sha2::Sha256::default();
    let mut stored_lines = 0usize;
    let mut stored_sites = false;
    let mut offset = 0;
    while offset < MAX_RECORD_LINES {
        let page = crate::decomp_store::read_decompilation_page(
            session.root,
            session.binary_id,
            entry,
            decompilation,
            offset,
            crate::decomp_store::MAX_DECOMPILATION_PAGE_LINES,
        )
        .ok()?;
        for line in &page.lines {
            sha2::Digest::update(&mut stored_text, line.text.as_bytes());
            sha2::Digest::update(&mut stored_text, b"\n");
            stored_lines += 1;
            stored_sites |= !line.call_sites.is_empty();
            for token in line
                .tokens
                .iter()
                .filter(|token| token.kind == TokenKind::Function)
            {
                let Some(EntityRef::Address { address }) = token.entity else {
                    continue;
                };
                let start = token.start as usize;
                let end = start + usize::from(token.len);
                if !line
                    .text
                    .get(start..end)
                    .is_some_and(|printed| printed.starts_with("sub_"))
                {
                    continue;
                }
                if !slot_names.contains_key(&address)
                    && let Some(name) = called_name(&model, entry, address)
                {
                    slot_names.insert(address, name);
                }
            }
        }
        match page.next_offset {
            Some(next) if next > offset => offset = next,
            _ => break,
        }
    }
    // Stored lines without call-site evidence (a sweep's decompilation)
    // that print the text the calls were resolved in hold each call on the
    // line that text prints it on.
    let mut calls = calls;
    let digest: [u8; 32] = sha2::Digest::finalize(stored_text).into();
    if !stored_sites && stored_lines == resolution.text.lines && digest == resolution.text.digest {
        for call in &mut calls {
            if let Some((first, copies)) = resolution
                .text
                .calls
                .get(&call.site)
                .and_then(|lines| lines.split_first())
            {
                call.line = Some(*first);
                call.copies = copies.to_vec();
            }
        }
    }
    let mut parameters: Vec<RecordedParameter> = Vec::new();
    for call in &resolution.calls {
        if let virtual_calls::Basis::Callers {
            parameter,
            sites,
            offset,
        } = call.basis
            && let Some(class) = call.class
            && !parameters.iter().any(|known| known.parameter == parameter)
        {
            parameters.push(RecordedParameter {
                parameter,
                class: model.classes[class].name.clone(),
                offset,
                sites,
            });
        }
    }
    parameters.sort_by_key(|known| known.parameter);
    Some(CallsRecord {
        empty_model: false,
        calls,
        unresolved: resolution.unresolved.clone(),
        truncated: resolution.truncated,
        slot_names: slot_names.into_iter().collect(),
        parameters,
        inputs: resolution.inputs.iter().cloned().collect(),
    })
}

fn decompile(session: &Session<'_>, answer: &Value, readable: bool) -> Option<Addition> {
    let artifact = answer["decompilation"]["artifact_id"].as_str()?;
    let entry = parse_hex(&answer["address"])?;
    let offset = answer["offset"].as_u64()? as usize;
    let returned = answer["lines_returned"].as_u64()? as usize;
    if returned == 0 {
        return None;
    }
    let lines = crate::onecall::answer_lines(
        session.root,
        session.binary_id,
        Some(session),
        entry,
        artifact,
        offset,
        returned,
    )
    .ok()?;
    // Texts as returned (possibly annotated).
    let evidence = answer["lines"].is_array();
    let mut texts: Vec<String> = if evidence {
        answer["lines"]
            .as_array()?
            .iter()
            .map(|row| {
                row["annotated_text"]
                    .as_str()
                    .or(row["text"].as_str())
                    .unwrap_or("")
                    .to_owned()
            })
            .collect()
    } else {
        answer["pseudocode"]
            .as_str()?
            .split_terminator('\n')
            .map(str::to_owned)
            .collect()
    };
    if texts.len() != lines.len() {
        texts.clear();
    }
    // What the other layers show, before this one changes it.
    let before = texts.clone();
    let mut changed = BTreeSet::new();
    let mut name_guesses = [0usize; 2];
    let mut value = virtual_layer(
        session,
        answer,
        entry,
        artifact,
        &lines,
        &mut texts,
        &mut changed,
        readable.then_some(&mut name_guesses),
    );
    // The declaration, typed from the function's own mangled symbol.
    let rewritten = changed.len();
    if offset == 0
        && let Some(signature) = signature::apply(
            session,
            answer,
            entry,
            artifact,
            &lines,
            &mut texts,
            &mut changed,
        )
    {
        let value = value.get_or_insert_with(|| json!({"applied": true, "substitutions": 0}));
        // Reported without a rewrite when a saved signature has the line.
        if changed.len() > rewritten {
            value["substitutions"] = json!(value["substitutions"].as_u64().unwrap_or(0) + 1);
        }
        value["signature"] = signature;
    }
    // The classes of the declaration's parameters: `this` of a function a
    // vtable holds, and parameters every caller passes an object of a
    // class in. Not where the function's own symbol typed it.
    if offset == 0
        && value
            .as_ref()
            .is_none_or(|value| value.get("signature").is_none())
        && let Some((parameters, line)) = declaration_classes(
            session,
            answer,
            entry,
            artifact,
            &lines,
            &mut texts,
            &mut changed,
        )
    {
        let value = value.get_or_insert_with(|| json!({"applied": true, "substitutions": 0}));
        value["parameters"] = parameters;
        if let Some(line) = line {
            value["this_line"] = json!(line);
        }
    }
    if offset == 0
        && let Some(value) = value.as_mut()
        && let Some(line) = class_line(session, entry, &lines, &texts)
    {
        value["class_line"] = json!(line);
    }
    // The fields the function uses through `this`, as members of its
    // class's structure: only for the whole function. With --readable,
    // also the parameters every caller passes an object of a class in (at
    // its start), typed as guesses: the callers in the image prove nothing.
    let guessed: Option<Vec<(u32, String)>> = readable.then(|| {
        value
            .as_ref()
            .and_then(|value| value["parameters"].as_array())
            .into_iter()
            .flatten()
            .filter(|row| row["basis"] == "callers" && row["subobject_offset"] == 0)
            .filter_map(|row| {
                Some((
                    u32::try_from(row["parameter"].as_u64()?).ok()?,
                    row["class"].as_str()?.to_owned(),
                ))
            })
            .collect()
    });
    if offset == 0
        && !texts.is_empty()
        && answer["next_offset"].is_null()
        && let Some(mut fields) = super::fields::apply(
            session,
            entry,
            &lines,
            &mut texts,
            &mut changed,
            !evidence,
            &before,
            guessed.as_deref(),
        )
    {
        let value = value.get_or_insert_with(|| json!({"applied": true, "substitutions": 0}));
        if let Some(readable) = fields
            .as_object_mut()
            .and_then(|fields| fields.remove("readable"))
        {
            value["readable"] = readable;
        }
        value["fields"] = fields;
    }
    // The line records of an answer with evidence have no `// assumes:` line
    // to say what an assumed name rests on.
    let assume = readable && !evidence;
    let mut assumed = Vec::new();
    if let Some(found) = vtable_names(session, &lines, &mut texts, &mut changed, assume) {
        let value = value.get_or_insert_with(|| json!({"applied": true, "substitutions": 0}));
        value["substitutions"] =
            json!(value["substitutions"].as_u64().unwrap_or(0) + found.places as u64);
        if !found.rows.is_empty() {
            value["vtables"] = json!(found.rows);
        }
        if !found.types.is_empty() {
            value["type_descriptors"] = json!(found.types);
        }
        assumed = found.assumed;
    }
    if name_guesses != [0, 0]
        && let Some(value) = value.as_mut()
    {
        let mut guesses = crate::decompile::guesses::Guesses::from_json(&value["readable"]);
        let [virtual_calls, inherited] = name_guesses;
        guesses.add(
            crate::decompile::guesses::Candidate::VirtualTarget,
            virtual_calls,
        );
        guesses.add(
            crate::decompile::guesses::Candidate::InheritedName,
            inherited,
        );
        value["readable"] = guesses.candidates_json();
    }
    if !assumed.is_empty()
        && let Some(value) = value.as_mut()
    {
        value["readable"][crate::decompile::guesses::ASSUMED_VTABLES] = json!(assumed);
    }
    let mut addition = Addition {
        pseudocode: None,
        line_texts: Vec::new(),
        key: "classes",
        value: value?,
    };
    if !texts.is_empty() && !changed.is_empty() {
        if evidence {
            addition.line_texts = changed
                .iter()
                .map(|&position| (position, texts[position].clone()))
                .collect();
        } else {
            let mut text = String::new();
            for line in &texts {
                text.push_str(line);
                text.push('\n');
            }
            addition.pseudocode = Some(text);
        }
    }
    Some(addition)
}

/// The line that says what the class in the function's own name rests on,
/// where the function is named after one of several classes and no vtable of
/// that class shows it is the function's: `// class: Shape inferred (..)`,
/// `// class: one of Dog, Cat (..)`.
fn class_line(
    session: &Session<'_>,
    entry: u64,
    lines: &[crate::decompile::SourceLine],
    texts: &[String],
) -> Option<String> {
    let (position, _) = lines
        .iter()
        .enumerate()
        .take(512)
        .find(|(_, line)| super::fields::parameter_ends(line, entry).is_some())?;
    let (_, model) = super::tools::prepared(session, false).ok()?.ok()?;
    let naming = model.naming(entry)?;
    // A name of the image or of a user stands for itself.
    if !texts.get(position)?.contains(&model.function_name(entry)?) {
        return None;
    }
    let classes = virtual_calls::classes_of_holders(&model, entry);
    match naming {
        super::Naming::Table(..) => None,
        super::Naming::Base(class, _) => Some(format!(
            "// class: {} inferred (the nearest base of the {} classes whose vtables hold the \
             function; the image has no vtable of its own), or the same code of {}",
            model.classes[class].name,
            classes.len(),
            listed_classes(&model, &classes)
        )),
        super::Naming::First(..) if classes.len() < 2 => None,
        super::Naming::First(..) => Some(format!(
            "// class: one of {} (their vtables hold the function; which of them or of their \
             bases it is from is not known)",
            listed_classes(&model, &classes)
        )),
    }
}

/// The names of `classes`, the first [`MAX_NOTED_CANDIDATES`] of them and the
/// number of the others.
fn listed_classes(model: &ClassModel, classes: &[usize]) -> String {
    let names: Vec<&str> = classes
        .iter()
        .take(MAX_NOTED_CANDIDATES)
        .map(|&class| model.classes[class].name.as_str())
        .collect();
    let mut listed = names.join(", ");
    if classes.len() > names.len() {
        listed.push_str(&format!(" and {} more", classes.len() - names.len()));
    }
    listed
}

/// Candidate classes a comment names before `and N more`.
const MAX_NOTED_CANDIDATES: usize = 3;

/// Printed before a parameter the code does not settle.
const DOUBTFUL: &str = "/*?*/ ";

/// The comment the declaration shows after each parameter whose class is
/// known, written into `texts`, and the rows of `classes.parameters`:
/// `this: Dog (proven: ...)` for the first parameter of a function only
/// vtables of Dog and its derived classes enter
/// ([`virtual_calls::proven_vtable_class`]), `this: one of Dog, Cat (...)`
/// when the tables of classes that share no base where it points hold it,
/// and `points to Dog (inferred: ...)` for a parameter every caller passes
/// an object of the class in. The declaration's types are left as they
/// are: the body's expressions are spelled for them.
///
/// A class the model gives `this` without proof is no comment: the line
/// returned second (`// this: Class_Dog inferred (Dog: ...)`), which the
/// text prints before the function, says what it rests on.
fn declaration_classes(
    session: &Session<'_>,
    answer: &Value,
    entry: u64,
    artifact: &str,
    lines: &[crate::decompile::SourceLine],
    texts: &mut [String],
    changed: &mut BTreeSet<usize>,
) -> Option<(Value, Option<String>)> {
    let (position, ends) = lines
        .iter()
        .enumerate()
        .take(512)
        .find_map(|(position, line)| {
            Some((position, super::fields::parameter_ends(line, entry)?))
        })?;
    if ends.is_empty() {
        return None;
    }
    let (index, model) = super::tools::prepared(session, false).ok()?.ok()?;
    if model.is_empty() {
        return None;
    }
    // Per parameter: the comment after it (none for an inferred `this`,
    // which `inferred_line` states) and its row.
    let mut notes: BTreeMap<u32, (Option<String>, Value)> = BTreeMap::new();
    let mut inferred_line = None;
    let name = |class: usize, offset: i64| {
        let name = &model.classes[class].name;
        if offset == 0 {
            name.clone()
        } else if offset > 0 {
            format!("{name} + 0x{offset:x}")
        } else {
            format!("{name} - 0x{:x}", offset.unsigned_abs())
        }
    };
    let proof = virtual_calls::proven_vtable_class(&model, entry)
        .map(|(class, offset)| (class, offset, None))
        .or_else(|| {
            virtual_calls::annotated_vtable_class(session, &model, entry)
                .map(|(class, offset, who)| (class, offset, Some(who)))
        });
    if let Some((class, offset, given)) = proof {
        let class_name = &model.classes[class].name;
        let at = if offset == 0 {
            String::new()
        } else {
            format!(" for the subobject at 0x{offset:x}")
        };
        let proven = match &given {
            None => "proven".to_owned(),
            Some(who) => format!("proven given annotation {who}"),
        };
        let mut row = json!({
            "parameter": 1,
            "class": class_name,
            "subobject_offset": offset,
            "basis": "vtable",
            "proven": given.is_none(),
        });
        if let Some(who) = &given {
            // The vtable sizes the proof rests on are annotations.
            row["given_annotation"] = json!(who);
        }
        notes.insert(
            1,
            (
                Some(format!(
                    "this: {} ({proven}: only vtables of {class_name} and of classes derived \
                     from it hold the function{at}, and no other code, data or symbol refers to \
                     it)",
                    name(class, offset)
                )),
                row,
            ),
        );
    } else if let Some((class, offset)) = virtual_calls::method_class(&model, &index, entry) {
        let by_symbol = model.slot_functions.get(&entry).is_none_or(|held| {
            !held
                .iter()
                .any(|&(table, _)| model.vtables[table].class.is_some())
        });
        let shown = name(class, offset);
        let class_name = &model.classes[class].name;
        let shared = (!by_symbol)
            .then(|| virtual_calls::is_shared_base(&model, entry, class))
            .flatten();
        let (basis, reason) = if by_symbol {
            (
                "symbol_scope",
                format!("its symbol names it a const member of {class_name}"),
            )
        } else if let Some(count) = shared {
            (
                "vtables_of_derived_classes",
                format!("the vtables of {count} classes that place one there hold the function"),
            )
        } else if offset == 0 {
            (
                "vtable",
                format!("{class_name}'s vtable holds the function"),
            )
        } else {
            (
                "vtable",
                format!("{class_name}'s vtable for its base at 0x{offset:x} holds the function"),
            )
        };
        // Why the vtables prove nothing here.
        let open = match (
            virtual_calls::vtable_class(&model, entry),
            &model.entered_elsewhere,
        ) {
            (None, _) => "",
            (Some(_), None) => "; the other references to it were not read",
            (Some(_), Some(_)) if model.extent_unknown.contains_key(&entry) => {
                "; a word holding it lies past what is known of its table's extent and may be \
                 other data"
            }
            (Some(_), Some(_)) => "; other code, data or a symbol refers to it too",
        };
        // The structure is named only where the classes header defines it.
        inferred_line =
            super::fields::header_struct(session, &index, &model, class, entry).map(|defined| {
                match defined {
                    Ok(struct_name) => {
                        format!("// this: {struct_name} inferred ({shown}: {reason}{open})")
                    }
                    Err(Some(loaded)) => format!(
                        "// this: {shown} inferred ({reason}{open}; the loaded type {loaded} gives \
                     its layout)"
                    ),
                    Err(None) => format!(
                        "// this: {shown} inferred ({reason}{open}; no structure is laid out for \
                     it)"
                    ),
                }
            });
        notes.insert(
            1,
            (
                None,
                json!({
                    "parameter": 1,
                    "class": class_name,
                    "subobject_offset": offset,
                    "basis": basis,
                    "inferred": true,
                }),
            ),
        );
    } else if let Some(classes) = virtual_calls::holder_classes(&model, entry) {
        let names: Vec<&str> = classes
            .iter()
            .map(|&class| model.classes[class].name.as_str())
            .collect();
        let listed = listed_classes(&model, &virtual_calls::classes_of_holders(&model, entry));
        // Where the list compared is cut short, the class the function is from
        // may be in none of it.
        let shared = if model.long_held.contains_key(&entry) {
            ""
        } else {
            "; no base is shared there"
        };
        notes.insert(
            1,
            (
                Some(format!(
                    "this: one of {listed} (their vtables hold the function{shared})"
                )),
                json!({
                    "parameter": 1,
                    "candidates": names,
                    "basis": "vtables_of_unrelated_classes",
                    "inferred": true,
                }),
            ),
        );
    }
    let object = notes.contains_key(&1);
    // Parameters whose class the callers give: only where the function's
    // virtual calls are resolved (the record the virtual layer read).
    if let Some(graph) = answer["graph"]["artifact_id"].as_str()
        && lines.iter().any(|line| line.text.contains(")("))
        && let Some(record) = calls_record(session, entry, Some((artifact, graph)))
    {
        for known in &record.parameters {
            notes.entry(known.parameter).or_insert_with(|| {
                let shown = if known.offset == 0 {
                    known.class.clone()
                } else {
                    format!("{} + 0x{:x}", known.class, known.offset)
                };
                let callers = if known.sites == 1 {
                    "its caller passes".to_owned()
                } else {
                    format!("all {} callers pass", known.sites)
                };
                let own_slot = (known.offset == 0)
                    .then(|| own_slot_call(&model, &record, known.parameter, &known.class))
                    .flatten();
                let mut row = json!({
                    "parameter": known.parameter,
                    "class": known.class,
                    "subobject_offset": known.offset,
                    "basis": "callers",
                    "callers": known.sites,
                    "inferred": true,
                });
                // The calls through the parameter carry the mark.
                let mark = record
                    .calls
                    .iter()
                    .map(|call| &call.row)
                    .filter(|call| {
                        call["basis"] == "callers" && call["parameter"] == known.parameter
                    })
                    .map(rebuilt_mark)
                    .find(|mark| !mark.is_empty())
                    .unwrap_or("");
                if !mark.is_empty() {
                    row["unless_rebuilt"] = json!(true);
                }
                let shown = format!("{shown}{mark}");
                let note = match own_slot {
                    Some(slot) => {
                        row["static_type"] = json!(true);
                        row["own_slot"] = json!(slot);
                        format!(
                            "points to {shown} (inferred: {callers} one, and it calls slot {slot}, \
                             which no base of {} at its start has)",
                            known.class
                        )
                    }
                    None => format!("points to {shown} (inferred: {callers} one)"),
                };
                (Some(note), row)
            });
        }
    }
    if notes.is_empty() {
        return None;
    }
    let mut line = None;
    let stored = &lines[position].text;
    let text = texts.get_mut(position)?;
    let mut rows = Vec::new();
    let mut edited = text.clone();
    // From the last parameter, so earlier places keep their offsets.
    // Parameter N is the Nth integer argument register of the image's
    // calling convention, which the declaration names.
    let registers: &[&str] = match (model.architecture.as_str(), model.format.as_str()) {
        ("x86_64", "pe") => &["rcx", "rdx", "r8", "r9"],
        ("x86_64", _) => &["rdi", "rsi", "rdx", "rcx", "r8", "r9"],
        ("aarch64", _) => &["x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7"],
        _ => return None,
    };
    for (&parameter, (note, row)) in notes.iter().rev() {
        let Some(register) = registers.get(parameter as usize - 1) else {
            continue;
        };
        let Some(&(_, end)) = ends.iter().find(|(name, _)| name == register) else {
            continue;
        };
        let Some(note) = note else {
            line = inferred_line.take();
            rows.push(row.clone());
            continue;
        };
        let suffix = stored.get(end..)?;
        if !edited.ends_with(suffix) {
            return None;
        }
        let at = edited.len() - suffix.len();
        edited.insert_str(at, &format!(" /* {note} */"));
        rows.push(row.clone());
    }
    if rows.is_empty() {
        return None;
    }
    rows.reverse();
    // The register of `this` is a parameter, whatever the code reads of it.
    if object
        && let Some(&(first, _)) = ends.first()
        && registers.first() == Some(&first)
    {
        edited = edited.replacen(&format!("({DOUBTFUL}"), "(", 1);
    }
    if *text != edited {
        *text = edited;
        changed.insert(position);
    }
    Some((json!(rows), line))
}

/// The slot of a virtual call the function makes through parameter
/// `parameter` (1-based), an object of class `class` at its start, that
/// no base of the class at offset 0 has: the call can only be made through
/// a pointer to the class itself, so that is the parameter's static type.
/// `None` when no such call is recorded, or when a base at offset 0 is
/// not known well enough to say which slots it has (a class whose
/// hierarchy was not read, so that no base list means nothing, a virtual
/// base, bases left unread, a base without its table at offset 0 in the
/// image, or a table whose end was not found).
pub(super) fn own_slot_call(
    model: &ClassModel,
    record: &CallsRecord,
    parameter: u32,
    class: &str,
) -> Option<usize> {
    let class = model.class(class)?;
    // The bases at offset 0, direct or not.
    let mut work = vec![(class, 0i64)];
    let mut seen = BTreeSet::new();
    let mut slots = 0usize;
    while let Some((next, at)) = work.pop() {
        if !seen.insert((next, at)) {
            continue;
        }
        if seen.len() > 256 {
            return None;
        }
        let known = &model.classes[next];
        if known.bases_partial || known.kind.is_none() {
            return None;
        }
        for base in &known.bases {
            if base.virtual_base {
                return None;
            }
            let offset = at.checked_add(base.offset)?;
            if offset != 0 {
                continue;
            }
            let base = base.class?;
            let table = model.vtable_of(base, 0)?;
            if !matches!(table.end, "non_code_word" | "next_table" | "symbol_end") {
                return None;
            }
            slots = slots.max(table.slots.len());
            work.push((base, 0));
        }
    }
    let name = &model.classes[class].name;
    record
        .calls
        .iter()
        .filter(|call| {
            call.row["basis"] == "callers"
                && call.row["parameter"] == parameter
                && call.row["class"] == name.as_str()
                && call.row.get("subobject_offset").is_none()
        })
        .map(|call| call.slot)
        .filter(|&slot| slot >= slots)
        .min()
}

/// The virtual calls and slot-function names of the returned lines, written
/// into `texts`; `None` when the class model adds nothing to this page.
/// `readable` counts the `--readable` guesses made, in that view: virtual
/// calls, and names after an inferred base.
#[allow(clippy::too_many_arguments)]
fn virtual_layer(
    session: &Session<'_>,
    answer: &Value,
    entry: u64,
    artifact: &str,
    lines: &[crate::decompile::SourceLine],
    texts: &mut [String],
    changed: &mut BTreeSet<usize>,
    mut readable: Option<&mut [usize; 2]>,
) -> Option<Value> {
    // Cheap exit: no indirect call and no unnamed call on the page. Lines
    // without call-site evidence (a sweep's decompilation) are searched
    // for the parenthesis a computed callee ends with.
    let evidence = lines.iter().any(|line| !line.call_sites.is_empty());
    let indirect = lines
        .iter()
        .any(|line| line.call_sites.iter().any(|site| site.indirect))
        || (!evidence && lines.iter().any(|line| line.text.contains(")(")));
    let unnamed = lines.iter().any(|line| {
        line.tokens.iter().any(|token| {
            token.kind == TokenKind::Function
                && line
                    .text
                    .get(token.start as usize..)
                    .is_some_and(|rest| rest.starts_with("sub_"))
        })
    });
    if !indirect && !unnamed {
        return None;
    }
    // Unnamed slot functions alone are named from the class model (built
    // with the reference index, the same in every process: never only
    // when this process happened to build it); only indirect calls make
    // it read or compute the function's record (the model and the
    // function's data flow).
    let record;
    let model;
    let slot_name: Box<dyn Fn(u64) -> Option<String>> = if indirect {
        let graph = answer["graph"]["artifact_id"].as_str()?;
        record = calls_record(session, entry, Some((artifact, graph)))?;
        if record.empty_model {
            return None;
        }
        let names = &record.slot_names;
        Box::new(move |address| {
            names
                .binary_search_by_key(&address, |(known, _)| *known)
                .ok()
                .map(|position| names[position].1.clone())
        })
    } else {
        model = super::tools::prepared(session, false).ok()?.ok()?.1;
        if model.is_empty() {
            return None;
        }
        record = Arc::new(CallsRecord::default());
        let model = &model;
        Box::new(move |address| called_name(model, entry, address))
    };
    let by_site: BTreeMap<u64, &RecordedCall> =
        record.calls.iter().map(|call| (call.site, call)).collect();
    let stated = StatedNames::of(session);
    let targets = crate::annotations::call_targets::sites_shown(session);
    let page_offset = answer["offset"].as_u64().unwrap_or(0) as usize;
    let mut by_line: BTreeMap<usize, Vec<&RecordedCall>> = BTreeMap::new();
    for call in &record.calls {
        for &line in call.line.iter().chain(&call.copies) {
            by_line.entry(line).or_default().push(call);
        }
    }
    let mut rows = Vec::new();
    let mut shown = BTreeSet::new();
    let mut substitutions = 0usize;
    let mut inherited = 0usize;
    for (position, line) in lines.iter().enumerate() {
        let sites = line
            .call_sites
            .iter()
            .filter(|site| site.indirect)
            .filter_map(|site| by_site.get(&site.source.address).copied())
            .chain(
                by_line
                    .get(&(page_offset + position))
                    .into_iter()
                    .flatten()
                    .copied(),
            );
        for call in sites {
            if shown.insert(call.site) && rows.len() < MAX_ROWS {
                rows.push(stated.row(call));
            }
            // The line that shows the call: a later one where the types
            // layer moved the value.
            let Some(position) = (position..texts.len())
                .find(|&at| texts[at].trim() != crate::types::present::READ_IN_PLACE)
            else {
                continue;
            };
            let text = &mut texts[position];
            // What a user states of the call stands for the guess, not for
            // what the object's class proves.
            if call.row["dynamic"] != true && targets.contains(&call.site) {
                continue;
            }
            // The name a user gave the slot's function, else the image's.
            let named = stated.of_call(call);
            let name = named.as_ref().unwrap_or(&call.name);
            // Only an object whose class is known exactly (its vtable
            // stored, or its constructor called, before the call, and no
            // call after that that may have rebuilt it) proves
            // the slot function that runs. Otherwise the call stays the
            // indirect call the code makes, with the static type's slot
            // function in a comment; `--readable` prints the name as a
            // guess.
            let exact = call.row["dynamic"] == true;
            let replaced = if exact {
                replace_callee(text, 8 * call.slot as u64, name)
            } else if readable.is_some() {
                let marked = format!("{name}{}", crate::decompile::guesses::MARKER);
                replace_callee(text, 8 * call.slot as u64, &marked)
            } else {
                None
            };
            match replaced {
                Some(replaced) => {
                    *text = replaced;
                    if !exact && let Some(guessed) = readable.as_deref_mut() {
                        guessed[0] += 1;
                    }
                    // The name is the static type's slot function: say so
                    // when a derived class overrides it, so the line does
                    // not read as a direct call.
                    let mark = rebuilt_mark(&call.row);
                    let note = overridden_note(&call.row);
                    if note.is_some() || !mark.is_empty() {
                        text.push_str(if text.contains("  // ") {
                            ", virtual"
                        } else {
                            "  // virtual"
                        });
                        text.push_str(mark);
                        text.push_str(note.as_deref().unwrap_or("").trim_start_matches("virtual"));
                    }
                }
                None => {
                    if !text.contains("// virtual: ") {
                        text.push_str("  // virtual: ");
                    } else {
                        text.push_str(", ");
                    }
                    text.push_str(name);
                    text.push_str(rebuilt_mark(&call.row));
                    if let Some(note) = overridden_note(&call.row) {
                        text.push(',');
                        text.push_str(note.trim_start_matches("virtual,"));
                    }
                }
            }
            changed.insert(position);
            substitutions += 1;
        }
        // Calls to slot functions the tables do not name.
        if let Some(text) = texts.get_mut(position)
            && *text == line.text
        {
            let mut tokens: Vec<_> = line
                .tokens
                .iter()
                .filter(|token| token.kind == TokenKind::Function)
                .collect();
            tokens.sort_by_key(|token| std::cmp::Reverse(token.start));
            let mut out = line.text.clone();
            for token in tokens {
                let Some(EntityRef::Address { address }) = token.entity else {
                    continue;
                };
                let start = token.start as usize;
                let end = start + usize::from(token.len);
                let Some(printed) = out.get(start..end) else {
                    continue;
                };
                if !printed.starts_with("sub_") {
                    continue;
                }
                let Some(name) = slot_name(address) else {
                    continue;
                };
                out.replace_range(start..end, &name);
                substitutions += 1;
                if name.ends_with(crate::decompile::guesses::MARKER) {
                    inherited += 1;
                }
            }
            if out != line.text {
                *text = out;
                changed.insert(position);
            }
        }
    }
    if rows.is_empty() && changed.is_empty() && record.unresolved.is_empty() {
        return None;
    }
    let mut value = json!({
        "applied": true,
        "virtual_calls": rows,
        "substitutions": substitutions,
        "note": NOTE,
    });
    if inherited > 0 {
        value["inherited_names"] = json!(inherited);
        value["inherited_names_note"] = json!(INHERITED_NOTE);
        if let Some(guessed) = readable {
            guessed[1] += inherited;
        }
    }
    let unresolved: Vec<Value> = record
        .unresolved
        .iter()
        .take(32)
        .map(|(site, slot)| json!({"site": hex(*site), "slot": slot}))
        .collect();
    if !unresolved.is_empty() {
        value["unresolved"] = json!(unresolved);
        value["unresolved_note"] =
            json!("Indirect calls through a vtable slot whose object's class is not known here.");
    }
    if record.truncated {
        value["status"] = json!("partial");
    }
    Some(value)
}

/// The vtables [`vtable_names`] named.
struct NamedVtables {
    /// A row of `classes.vtables` for each table the image proves.
    rows: Vec<Value>,
    /// A row of `classes.type_descriptors` for each named one.
    types: Vec<Value>,
    /// The tables only assumed to be vtables: `Dog::vftable (g_4038)`.
    assumed: Vec<String>,
    /// How many places print one.
    places: usize,
}

/// What proves that `table` is a vtable of the class its header names: its
/// MSVC complete object locator, which source code cannot write, or the ELF
/// `_ZTV` symbol that covers it. An Itanium header without the symbol, an
/// offset word and a `type_info` pointer before code addresses, proves
/// nothing: `struct { long flags; const std::type_info *type; Make make; }`
/// has the same bytes, and any code may store its address as a constructor
/// does.
fn vtable_basis(model: &ClassModel, table: &super::Vtable) -> Option<&'static str> {
    match table.source {
        super::Source::MsvcRtti => Some("locator"),
        super::Source::ItaniumRtti if model.symbol_vtables.contains(&table.address) => {
            Some("symbol")
        }
        _ => None,
    }
}

/// Whether `table` has the form of a vtable: an Itanium header before slots
/// of which one holds code or the runtime's `__cxa_pure_virtual`. (The
/// destructor slots of an abstract class may be null.)
fn vtable_form(table: &super::Vtable) -> bool {
    table.source == super::Source::ItaniumRtti
        && table.slots.iter().any(|slot| match slot {
            super::SlotTarget::Code(_) => true,
            super::SlotTarget::Import(name) => name.split('@').next() == Some("__cxa_pure_virtual"),
            super::SlotTarget::Null => false,
        })
}

/// Name the vtables whose address the returned lines print as an unnamed
/// data object (`&g_1801caee0`), in `texts`: `&Dog::vftable`. Only a table
/// proven to be one is named ([`vtable_basis`]), and with `assume` also one
/// that has the form ([`vtable_form`]). The type descriptor of a class, which
/// is its `type_info` object, prints as `&typeid(Dog)` ([`type_info_name`]).
fn vtable_names(
    session: &Session<'_>,
    lines: &[crate::decompile::SourceLine],
    texts: &mut [String],
    changed: &mut BTreeSet<usize>,
    assume: bool,
) -> Option<NamedVtables> {
    let mut places: Vec<(usize, u64, String)> = Vec::new();
    for (position, (line, text)) in lines.iter().zip(texts.iter()).enumerate() {
        for token in &line.tokens {
            let Some(EntityRef::Address { address }) = token.entity else {
                continue;
            };
            let printed = format!("&g_{address:x}");
            if text.contains(&printed)
                && !places
                    .iter()
                    .any(|place| (place.0, place.1) == (position, address))
            {
                places.push((position, address, printed));
            }
        }
    }
    // The index the model needs is not built only to find that no address
    // here is a table's.
    if places.is_empty()
        || !matches!(session.stored_function_index(), Ok(Some(_)))
            && !super::tools::may_hold_vtable(session, places.iter().map(|place| place.1))
    {
        return None;
    }
    let (_, model) = super::tools::prepared(session, false).ok()?.ok()?;
    // Each table's name and what proves it.
    let mut names: BTreeMap<u64, Option<(String, Option<&'static str>)>> = BTreeMap::new();
    let mut shown = BTreeSet::new();
    let mut named = 0usize;
    for (position, address, printed) in places {
        let Some((name, _)) = names.entry(address).or_insert_with(|| {
            let Some(&table) = model.by_address.get(&address) else {
                return Some((type_info_name(&model, address)?, None));
            };
            let table = &model.vtables[table];
            let basis = vtable_basis(&model, table);
            if basis.is_none() && !(assume && vtable_form(table)) {
                return None;
            }
            Some((vtable_name(&model, address)?, basis))
        }) else {
            continue;
        };
        let text = &mut texts[position];
        let mut out = String::with_capacity(text.len() + name.len());
        let mut rest = text.as_str();
        let mut replaced = 0usize;
        while let Some(at) = rest.find(&printed) {
            let (before, after) = (&rest[..at], &rest[at + printed.len()..]);
            out.push_str(before);
            // The address of the whole name, not of a longer one and not
            // the end of `&&g_...`.
            if before.ends_with('&')
                || after.starts_with(|next: char| next.is_ascii_alphanumeric() || next == '_')
            {
                out.push_str(&printed);
            } else {
                out.push('&');
                out.push_str(name);
                replaced += 1;
            }
            rest = after;
        }
        out.push_str(rest);
        if replaced > 0 {
            *text = out;
            named += replaced;
            shown.insert(address);
            changed.insert(position);
        }
    }
    if named == 0 {
        return None;
    }
    let mut rows = Vec::new();
    let mut types = Vec::new();
    let mut assumed = Vec::new();
    for (address, name) in names {
        let Some((name, basis)) = name.filter(|_| shown.contains(&address)) else {
            continue;
        };
        if !model.by_address.contains_key(&address) {
            if types.len() < MAX_ROWS {
                types.push(json!({"address": hex(address), "name": name}));
            }
            continue;
        }
        let Some(basis) = basis else {
            assumed.push(format!("{name} (g_{address:x})"));
            continue;
        };
        let table = &model.vtables[*model.by_address.get(&address)?];
        if rows.len() < MAX_ROWS {
            rows.push(json!({
                "address": hex(address),
                "name": name,
                "basis": basis,
                "class": shown_class(&model.classes[table.class?])?,
                "subobject_offset": table.offset,
                "source": table.source,
            }));
        }
    }
    Some(NamedVtables {
        rows,
        types,
        assumed,
        places: named,
    })
}

/// `typeid(Dog)` for the `type_info` object at `address`: the class's MSVC
/// type descriptor or Itanium typeinfo object. None where another object of
/// the image describes a class of the same name (two translation units may
/// each have an `(anonymous namespace)::Dog`), or may.
fn type_info_name(model: &ClassModel, address: u64) -> Option<String> {
    let mut described = model
        .classes
        .iter()
        .filter(|class| class.type_info == Some(address));
    let class = described.next().filter(|_| described.next().is_none())?;
    let shown = shown_class(class)?;
    let shared = model.classes.iter().any(|other| {
        other.type_info != Some(address) && shown_class(other).is_some_and(|name| name == shown)
    });
    (!shared && model.vtables.len() < super::MAX_VTABLES).then(|| format!("typeid({shown})"))
}

/// The name of the vtable whose first slot is at `address`, when the RTTI
/// before it says which class it belongs to: `Dog::vftable` for the table
/// at the start of a `Dog`, `Dog::vftable_at_0x10` for the one of the
/// subobject at offset 0x10. The address is added (`Dog::vftable_180003210`)
/// where that would not tell two tables apart:
///
/// - another table of the image has the same class name and offset (two
///   translation units may each have an `(anonymous namespace)::Dog`);
/// - an Itanium class has a virtual base and no `_ZTV` symbol covers the
///   table: it may be a construction vtable, the one a base's constructor
///   gives an object of a derived class.
fn vtable_name(model: &ClassModel, address: u64) -> Option<String> {
    let table = &model.vtables[*model.by_address.get(&address)?];
    let class = &model.classes[table.class?];
    if table.source.inferred() || table.offset < 0 {
        return None;
    }
    let shown = shown_class(class)?;
    let mut name = format!("{shown}::vftable");
    if table.offset != 0 {
        name.push_str(&format!("_at_{:#x}", table.offset));
    }
    let shared = model.vtables.iter().any(|other| {
        other.address != address
            && other.offset == table.offset
            && other
                .class
                .and_then(|other| shown_class(&model.classes[other]))
                .is_some_and(|other| other == shown)
    });
    let construction = model.abi == super::Abi::Itanium
        && !model.symbol_vtables.contains(&address)
        && may_have_virtual_base(model, table.class?);
    // A model that stopped at a bound may lack the other table.
    if shared || construction || model.vtables.len() >= super::MAX_VTABLES {
        name.push_str(&format!("_{address:x}"));
    }
    Some(name)
}

/// The name of a class to print: as its RTTI spells it, or for an MSVC
/// class defined in a function ([`local_class`]).
fn shown_class(class: &super::Class) -> Option<Cow<'_, str>> {
    if class.demangled {
        return Some(Cow::Borrowed(&class.name));
    }
    local_class(class.raw_name.as_deref()?).map(Cow::Owned)
}

/// The name of a class an MSVC type descriptor places in a block of a
/// function: `.?AUSink@?1??read@File@@QEAAHXZ@` is
/// `` `File::read'::`2'::Sink ``, spelled as undname does without the
/// function's type. Overloads therefore read alike; [`vtable_name`] tells
/// their tables apart. Only a function whose name and scopes are plain
/// identifiers is read: a digit there refers back to an earlier name.
fn local_class(raw: &str) -> Option<String> {
    let identifier = |part: &str| {
        part.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_')
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
    };
    let rest = raw.strip_prefix(".?A")?;
    let rest = rest.strip_prefix(['U', 'V', 'T'])?;
    let (class, rest) = rest.split_once("@?")?;
    // The number of the block: a digit is one less, else base 16 in the
    // letters A to P up to an `@`.
    let first = rest.chars().next()?;
    let (block, rest) = if let Some(digit) = first.to_digit(10) {
        (u64::from(digit) + 1, &rest[1..])
    } else {
        let (digits, rest) = rest.split_once('@')?;
        if digits.is_empty() || digits.len() > 8 {
            return None;
        }
        let mut number = 0;
        for digit in digits.bytes() {
            number = number * 16 + u64::from(digit.checked_sub(b'A').filter(|&d| d < 16)?);
        }
        (number, rest)
    };
    let (function, _) = rest.strip_prefix("??")?.split_once("@@")?;
    let mut scopes: Vec<&str> = function.split('@').collect();
    if !identifier(class) || !scopes.iter().all(|scope| identifier(scope)) || !raw.ends_with('@') {
        return None;
    }
    scopes.reverse();
    Some(format!("`{}'::`{block}'::{class}", scopes.join("::")))
}

/// Whether a class has a virtual base, itself or through a base, or its
/// bases are not all known.
fn may_have_virtual_base(model: &ClassModel, class: usize) -> bool {
    let mut seen = BTreeSet::new();
    let mut work = vec![class];
    while let Some(next) = work.pop() {
        if !seen.insert(next) {
            continue;
        }
        let class = &model.classes[next];
        if class.bases_partial || class.kind.is_none() {
            return true;
        }
        for base in &class.bases {
            let Some(known) = base.class.filter(|_| !base.virtual_base) else {
                return true;
            };
            work.push(known);
        }
    }
    false
}

fn subject_address(answer: &Value) -> Option<u64> {
    parse_hex(&answer["subject"]["function"]["address"])
}

fn callees(session: &Session<'_>, answer: &Value) -> Option<Addition> {
    let entry = subject_address(answer)?;
    let record = calls_record(session, entry, None)?;
    if record.empty_model || record.calls.is_empty() {
        return None;
    }
    let stated = StatedNames::of(session);
    let rows: Vec<Value> = record
        .calls
        .iter()
        .take(MAX_ROWS)
        .map(|call| stated.row(call))
        .collect();
    Some(Addition {
        pseudocode: None,
        line_texts: Vec::new(),
        key: "virtual_callees",
        value: json!({"calls": rows, "total": record.calls.len(), "note": NOTE}),
    })
}

fn callers(session: &Session<'_>, answer: &Value) -> Option<Addition> {
    let function = subject_address(answer)?;
    let (index, model) = super::tools::prepared(session, false).ok()?.ok()?;
    let held = model.slot_functions.get(&function)?;
    let holders: BTreeSet<usize> = held
        .iter()
        .filter_map(|&(table, _)| model.vtables[table].class)
        .collect();
    // Candidates: methods, constructors, destructors and table writers of
    // the classes whose tables hold the function, and functions whose
    // mangled parameters name one of them.
    let mut candidates = BTreeSet::new();
    for &class in &holders {
        let entry = &model.classes[class];
        for &table in &entry.vtables {
            for target in &model.vtables[table].slots {
                if let SlotTarget::Code(f) = target {
                    candidates.insert(*f);
                }
            }
            candidates.extend(model.vtables[table].stores.iter().copied());
        }
        candidates.extend(entry.methods.iter().map(|(f, _)| *f));
        candidates.extend(entry.constructors.iter().map(|(f, _)| *f));
        candidates.extend(entry.destructors.iter().map(|(f, _)| *f));
    }
    let macho = model.format == "macho";
    let names: BTreeSet<&str> = holders
        .iter()
        .map(|&class| model.classes[class].name.as_str())
        .collect();
    for ordinal in 0..index.name_count().min(1_000_000) {
        let name = index.name(ordinal);
        if name.kind != crate::function_index::NameKind::Function || name.function.is_none() {
            continue;
        }
        let raw = if macho {
            name.name.strip_prefix('_').unwrap_or(name.name)
        } else {
            name.name
        };
        if !raw.starts_with("_Z") || !names.iter().any(|class| raw.contains(*class)) {
            continue;
        }
        if let Some(symbol) = demangle::itanium_symbol(raw)
            && symbol.params.iter().any(|param| {
                virtual_calls::pointee_class(param, &model).is_some_and(|c| holders.contains(&c))
            })
        {
            candidates.insert(name.address);
        }
    }
    candidates.remove(&function);
    let total = candidates.len();
    let mut rows = Vec::new();
    let mut failed = 0usize;
    let stated = StatedNames::of(session);
    let searched = total.min(MAX_CALLER_CANDIDATES);
    let mut done = 0usize;
    for &candidate in candidates.iter().take(searched) {
        if caller_search_ends(session.calls_stored.get(), failed, || {
            session.search_time_ended()
        }) {
            break;
        }
        done += 1;
        let Some(record) = calls_record(session, candidate, None) else {
            failed += 1;
            continue;
        };
        for call in &record.calls {
            if call.target == Some(function) && rows.len() < MAX_ROWS {
                let mut row = stated.row(call);
                row["function"] = json!({
                    "address": hex(candidate),
                    "name": stated
                        .name(candidate)
                        .or_else(|| short_name(&index, candidate, macho)),
                });
                rows.push(row);
            }
        }
    }
    let mut value = json!({
        "callers": rows,
        "candidates_searched": done,
        "status": if done < total || failed > 0 { "partial" } else { "complete" },
        "note": format!("{NOTE} Only candidate functions are searched: the methods, constructors, destructors and table writers of the classes whose vtables hold this function, and functions whose mangled parameters name those classes."),
    });
    if done < searched {
        value["unfinished"] = json!(format!(
            "Not finished: the time budget ended after {done} of the {searched} functions to \
             search for virtual calls of this function, and callers may be missing. Repeat the \
             same call to go on from there, or pass a larger budget_ms."
        ));
    }
    if total > MAX_CALLER_CANDIDATES {
        value["partial_reason"] = json!(format!(
            "{total} candidate functions; the first {MAX_CALLER_CANDIDATES} are searched"
        ));
    }
    if failed > 0 {
        value["not_analysed"] = json!(failed);
    }
    Some(Addition {
        pseudocode: None,
        line_texts: Vec::new(),
        key: "virtual_callers",
        value,
    })
}

#[cfg(test)]
mod tests {
    use super::signature::{Passed, Returned, classify, parameter_types, returned, returned_with};
    use super::{MIN_CALLER_CANDIDATES, caller_search_ends, replace_callee};
    use crate::classes::demangle::itanium_symbol;

    #[test]
    fn a_function_that_fails_counts_as_searched() {
        let few = MIN_CALLER_CANDIDATES;
        assert!(!caller_search_ends(few - 1, 0, || true));
        assert!(caller_search_ends(few, 0, || true));
        assert!(caller_search_ends(1, few - 1, || true));
        assert!(!caller_search_ends(few, few, || false));
        // The repeat would stop at the same place.
        assert!(!caller_search_ends(0, few, || true));
    }

    fn placed(mangled: &str, shown: usize) -> Result<Vec<String>, &'static str> {
        let symbol = itanium_symbol(mangled).unwrap();
        parameter_types(&symbol, shown).map(|typed| {
            typed
                .into_iter()
                .map(|parameter| parameter.spelled)
                .collect()
        })
    }

    #[test]
    fn symbol_parameters_take_one_integer_location_each_or_are_refused() {
        assert_eq!(classify("Animal const*"), Ok(Passed::Address));
        assert_eq!(classify("int* const"), Ok(Passed::Address));
        assert_eq!(
            classify("std::vector<int, std::allocator<int> > const&"),
            Ok(Passed::Address)
        );
        assert_eq!(classify("unsigned long"), Ok(Passed::Integer));
        assert_eq!(classify("bool"), Ok(Passed::Integer));
        assert_eq!(classify("double"), Err("floating_point_parameter"));
        assert_eq!(classify("..."), Err("variadic"));
        assert_eq!(classify("__int128"), Err("wide_integer_parameter"));
        assert_eq!(classify("Color"), Err("by_value_named_type"));
        assert_eq!(
            classify("std::basic_string_view<char, std::char_traits<char> >"),
            Err("by_value_named_type")
        );
        assert_eq!(classify("void (*)(int)"), Err("unsupported_declarator"));

        // int use_animal(const Animal*), int f(int, char const*)
        assert_eq!(
            placed("_Z10use_animalPK6Animal", 1).unwrap(),
            ["Animal const*"]
        );
        assert_eq!(placed("_Z1fiPKc", 2).unwrap(), ["int", "char const*"]);
        // An unused trailing parameter or a hidden result pointer changes
        // the count: the order of the locations is then not known.
        assert_eq!(placed("_Z1fiPKc", 1), Err("parameter_count_differs"));
        assert_eq!(placed("_Z1fiPKc", 3), Err("parameter_count_differs"));
        assert_eq!(placed("_Z1fd", 1), Err("floating_point_parameter"));
        assert_eq!(placed("_Z1fiz", 2), Err("variadic"));
        // A const member function and a constructor have an object first.
        assert_eq!(
            placed("_ZNK6Animal8describeEi", 2).unwrap(),
            ["Animal const*", "int"]
        );
        assert_eq!(placed("_ZN6CircleC1Ei", 2).unwrap(), ["Circle*", "int"]);
        // A unified constructor takes the in-charge flag and the VTT
        // first; a base-object one may take a VTT, so its parameters'
        // locations are not known.
        assert_eq!(
            placed("_ZN6CircleC4Ei", 4).unwrap(),
            ["Circle*", "int", "void**", "int"]
        );
        assert_eq!(
            placed("_ZN6CircleD4Ev", 3).unwrap(),
            ["Circle*", "int", "void**"]
        );
        assert_eq!(placed("_ZN6CircleC2Ei", 2), Err("vtt_unknown"));
        assert_eq!(placed("_ZN6CircleD2Ev", 1).unwrap(), ["Circle*"]);
        assert_eq!(
            placed("_ZNK6Animal8describeEi", 1),
            Err("parameter_count_differs")
        );
        // `ns::f(int)`, a static member and a non-const member mangle alike.
        assert_eq!(placed("_ZN2ns1fEi", 1), Err("object_parameter_unknown"));
        assert_eq!(placed("_ZN2ns1fEi", 2), Err("object_parameter_unknown"));
        assert_eq!(placed("_ZTV6Animal", 0), Err("special_symbol"));
    }

    #[test]
    fn a_class_scope_and_one_more_location_place_the_object_parameter() {
        use super::signature::parameter_types_in;
        let symbol = itanium_symbol("_ZN3Dog4barkEi").unwrap();
        let dog = |scope: &str| scope == "Dog";
        let typed = parameter_types_in(&symbol, 2, dog).unwrap();
        let spelled: Vec<_> = typed.iter().map(|t| t.spelled.as_str()).collect();
        assert_eq!(spelled, ["Dog*", "int"]);
        assert!(typed[0].implicit_this && typed[0].object_from_class_scope);
        assert!(!typed[1].implicit_this && !typed[1].object_from_class_scope);
        // As many locations as parameters: a static member function.
        let typed = parameter_types_in(&symbol, 1, dog).unwrap_err();
        assert_eq!(typed, "object_parameter_unknown");
        // A scope that is not a class of the image: a namespace, say.
        let symbol = itanium_symbol("_ZN2ns1fEi").unwrap();
        assert_eq!(
            parameter_types_in(&symbol, 2, dog).unwrap_err(),
            "object_parameter_unknown"
        );
        // A const member function does not need the class.
        let symbol = itanium_symbol("_ZNK6Animal8describeEi").unwrap();
        let typed = parameter_types_in(&symbol, 2, |_| false).unwrap();
        assert!(typed[0].implicit_this && !typed[0].object_from_class_scope);
    }

    #[test]
    fn spellings_are_compared_without_spacing_keywords_and_qualifier_order() {
        use super::signature::spelling_key;
        for (symbol, saved) in [
            ("Animal const*", "const Animal *"),
            ("Animal const*", "const struct Animal*"),
            ("char const* const*", "const char *const *"),
            ("int const volatile&", "volatile const int &"),
            ("unsigned long", "unsigned  long"),
            ("const", "const"),
        ] {
            assert_eq!(
                spelling_key(symbol, true),
                spelling_key(saved, true),
                "{symbol} / {saved}"
            );
        }
        for (symbol, saved) in [
            ("Animal const*", "Animal *"),
            ("char const* const*", "char *const *"),
            ("Animal*", "Animal **"),
            ("Animal*", "Animal &"),
            ("Animal*", "char *"),
            ("unsigned int", "uint"),
        ] {
            assert_ne!(
                spelling_key(symbol, true),
                spelling_key(saved, true),
                "{symbol} / {saved}"
            );
        }
        // Only the qualifiers differ.
        assert_eq!(
            spelling_key("char const* const*", false),
            spelling_key("char **", false)
        );
        assert_ne!(
            spelling_key("Animal*", false),
            spelling_key("char *", false)
        );
    }

    #[test]
    fn a_return_is_32_bits_wide_only_where_the_text_shows_the_extension() {
        for proven in [
            "(uint64_t)((uint32_t)Animal::speak(rdi) /* arguments inferred */ + (uint32_t)v1)",
            "(uint64_t)((uint32_t)(**(uint64_t*)(*(uint64_t*)rdi))(rdi) + (uint32_t)v1)",
            "(uint64_t)(uint32_t)v5",
            "(uint64_t)*(uint32_t*)(rdi + 0x8)",
            "(uint64_t)((uint32_t)rsi << 1)",
            "(uint64_t)((uint32_t)f(\"a) (b\", 1) * 3)",
            // The readable-text layer's forms: the extension is C's own.
            "(uint32_t)Animal::speak(rdi) /* arguments inferred */ + (uint32_t)v1",
            "(uint32_t)v5",
            "*(uint32_t*)(rdi + 0x8)",
            "(uint32_t)rsi << 1",
        ] {
            assert_eq!(returned(proven), Returned::ZeroExtended32, "{proven}");
        }
        let narrow = ["v1"];
        for (proven, words) in [
            (
                "(int8_t)*(uint8_t*)f(rdi) /* arguments inferred */ + v1",
                true,
            ),
            ("(int8_t)v2 + (uint32_t)v3", true),
            // `int`, a wider name, and a shift of an `int`.
            ("(int8_t)v2 + (int16_t)v3", false),
            ("(int8_t)v2 + v1 + v4", false),
            ("(int8_t)v2 << v1", false),
        ] {
            let expected = if words {
                Returned::ZeroExtended32
            } else {
                Returned::Unknown
            };
            assert_eq!(returned_with(proven, &narrow), expected, "{proven}");
        }
        for unknown in [
            "(uint32_t)",
            "(uint32_t)v5 < (uint32_t)v6",
            "(uint32_t)v5 ? (uint32_t)v6 : v7",
            "0 - (uint32_t)v2",
            "*(uint64_t*)rdi",
        ] {
            assert_eq!(returned(unknown), Returned::Unknown, "{unknown}");
        }
        assert_eq!(returned("0"), Returned::SmallConstant);
        assert_eq!(returned("0xffffffff"), Returned::SmallConstant);
        for unknown in [
            // A variable, a call, a 64-bit sum, a sign extension.
            "v1",
            "rdi",
            "f(rdi)",
            "0x100000000",
            "(uint64_t)(uint32_t)v5 + v2",
            "(uint64_t)((uint32_t)v5) + v2",
            "(uint64_t)(int32_t)v5",
            "(uint64_t)(int64_t)(int32_t)v5",
            // `sete al` over what the register held: a byte, not 32 bits.
            "(uint64_t)(uint32_t)((v3 & 0xffffffffffffff00) | (uint64_t)(uint8_t)(v4 == 0))",
            // A narrower operand, a comparison, a conditional.
            "(uint64_t)(uint8_t)v5",
            "(uint64_t)(v5 + 1)",
            "(uint64_t)((uint32_t)v5 < (uint32_t)v6)",
            "(uint64_t)((uint32_t)v5 ? (uint32_t)v6 : v7)",
            "(uint64_t)((uint32_t)v5 + )",
            "(uint64_t)((uint32_t)v5",
            "(uint64_t)",
            "",
        ] {
            assert_eq!(returned(unknown), Returned::Unknown, "{unknown}");
        }
        // Names declared `uint32_t`: 32 bits only when every operand is.
        let narrow = ["x0", "v1"];
        for extended in ["x0", "x0 + 0x47", "x0 * v1", "x0 + (uint32_t)v2"] {
            assert_eq!(
                returned_with(extended, &narrow),
                Returned::ZeroExtended32,
                "{extended}"
            );
        }
        for unknown in ["x0 + v2", "x0 < v1", "x0 + 0x100000000", "v2 + x0"] {
            assert_eq!(
                returned_with(unknown, &narrow),
                Returned::Unknown,
                "{unknown}"
            );
        }
    }

    /// Counts why symbols are refused. `ZWORD_SIGNATURE_ROWS` names a file
    /// of `mangled<TAB>shown parameter count<TAB>APPLIED or nothing` lines:
    /// the third column says whether a `decompile` answer typed the
    /// declaration, so a symbol that places its parameters and is still
    /// not shown was refused by the body checks.
    #[test]
    #[ignore = "measurement over the symbols named in ZWORD_SIGNATURE_ROWS"]
    fn measure_symbol_signature_refusals() {
        let path = std::env::var("ZWORD_SIGNATURE_ROWS").expect("ZWORD_SIGNATURE_ROWS");
        let mut counts = std::collections::BTreeMap::<String, usize>::new();
        for row in std::fs::read_to_string(path).unwrap().lines() {
            let mut fields = row.split('\t');
            let (Some(mangled), Some(shown)) = (fields.next(), fields.next()) else {
                continue;
            };
            let applied = fields.next() == Some("APPLIED");
            let raw = if mangled.starts_with("__Z") {
                &mangled[1..]
            } else {
                mangled
            };
            let outcome = match itanium_symbol(raw) {
                None => "not_decoded",
                Some(symbol) => match parameter_types(&symbol, shown.trim().parse().unwrap()) {
                    Ok(typed) if typed.is_empty() => "placed_no_parameters",
                    Ok(_) => "placed",
                    Err(reason) => reason,
                },
            };
            let outcome = format!("{outcome}{}", if applied { " (shown)" } else { "" });
            println!("{outcome}\t{mangled}");
            *counts.entry(outcome).or_default() += 1;
        }
        println!("{counts:#?}");
    }

    /// Spellings of undname (`?1?` is block 2, `?CI@?` block 40), without
    /// the function's type.
    #[test]
    fn classes_of_a_function_are_named_by_it() {
        let named = super::local_class;
        assert_eq!(
            named(".?AUSink@?1??read@File@@QEAAHXZ@").as_deref(),
            Some("`File::read'::`2'::Sink")
        );
        assert_eq!(
            named(".?AVSink@?CI@??run@@YAXH@Z@").as_deref(),
            Some("`run'::`40'::Sink")
        );
        for refused in [
            // A back reference, a constructor, a template, an anonymous
            // namespace, an enum, and names cut short.
            ".?AUSink@?1??read@File@1@QEAAHXZ@",
            ".?AUSink@?1???0File@@QEAA@XZ@",
            ".?AUSink@?1???$read@H@File@@QEAAHXZ@",
            ".?AUSink@?1??read@?A0x12345678@@YAHXZ@",
            ".?AW4Sink@?1??read@File@@QEAAHXZ@",
            ".?AUSink@?1??read@File",
            ".?AUSink@?",
            ".?AUSink@@",
        ] {
            assert_eq!(named(refused), None, "{refused}");
        }
    }

    #[test]
    fn callee_expressions_are_replaced_only_when_unambiguous() {
        let line = "    uint64_t v1 = (**(uint64_t*)(*(uint64_t*)rdi + 0x28))(rdi, 4);";
        assert_eq!(
            replace_callee(line, 0x28, "Animal::describe").unwrap(),
            "    uint64_t v1 = Animal::describe(rdi, 4);"
        );
        let slot0 = "    return (**(uint64_t*)(*(uint64_t*)rdi))(rdi) + v1;";
        assert_eq!(
            replace_callee(slot0, 0, "Animal::speak").unwrap(),
            "    return Animal::speak(rdi) + v1;"
        );
        // Another slot, no argument list, two candidates, unbalanced text.
        assert!(replace_callee(line, 0x30, "x").is_none());
        assert!(replace_callee("(**(uint64_t*)(*(uint64_t*)rdi + 0x28))", 0x28, "x").is_none());
        let two = "f((**(T*)(*(T*)a))(a), (**(T*)(*(T*)b))(b));";
        assert!(replace_callee(two, 0, "x").is_none());
        assert!(replace_callee("(**((((", 0, "x").is_none());
    }
}
