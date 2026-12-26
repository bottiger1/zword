//! The `--readable` view of decompiled text (`zword decompile --readable`,
//! `zword sweep-export --readable`, MCP `decompile` with `readable`).
//!
//! Where the evidence allows more than one rendering, the default text
//! keeps the one that is exact whatever the source was. This view prints
//! the likelier one instead and marks every such guess with [`MARKER`]; a
//! line before the function's declaration gives the count. A guess only
//! picks among renderings the code allows: what a guess replaced is kept
//! in a `/*~ ... */` comment where it would otherwise be lost. It is
//! applied last, to the text every other layer and the quiet view wrote;
//! nothing is stored, and the default text does not change. (Not to be
//! confused with the readable declarations layer, which is part of the
//! stored text.)
//!
//! Candidates made here, from the shown text of a whole function:
//! - inferred return type: a function whose return type the callers
//!   decide (`// return type: inferred T (...)`, `return_type`) and whose
//!   declaration claims none (`/*?*/`) is declared `T /*~*/` (`void`,
//!   `uint64_t` or `double`); its returns drop the `/*?*/`, and under
//!   `void` give nothing (`unread_text::drop_results`: a call stays as a
//!   statement, another value as a comment, `return /*~ v1 */;`). Such a type rests on the callers alone: it is no signature to
//!   hook or detour the function with.
//! - likely void: a function declared `uint64_t` that returns on some path
//!   with no value (`return;`: the return register holds its entry value
//!   or an unknown one there) and returns no constant on any other is
//!   declared `void /*~*/`. Its other returns keep their calls; a value
//!   without a call moves into a comment, `return /*~ v1 */;`. The same
//!   where the evidence of an unknown type says RAX looks left over
//!   (`left_over`), its returns then giving nothing.
//! - byte result: a function declared `uint64_t` of which a return writes
//!   only RAX's low byte over what the register held,
//!   `return (v1 & 0xffffffffffffff00) | 1;` (`mov al, 1`, `setcc al`: a
//!   `bool` or `char` result, whose upper bits the conventions leave
//!   undefined), and every other one does, or returns a constant below
//!   0x100, a call's result or a value the function holds or reads as a
//!   byte, is declared `uint8_t /*~*/`. Each such return gives the byte,
//!   `return 1;`, and a value read as a byte its low byte,
//!   `return (uint8_t)v1;`.
//! - compare without NaNs: `islessgreater(a, b)` (an equality compare
//!   that does not test for unordered operands, as fast floating-point
//!   code compiles `!=`) prints `a != b /*~*/`, and `!islessgreater(a, b)`
//!   prints `a == b /*~*/`, unless the function also tests the same
//!   operands with `isunordered`.
//! - counted loop: `v = K; while (true) { ...; if (v == C) break;
//!   v = v + 1; }`, constants K <= C, prints
//!   `for (v = K; v < C + 1 /*~*/; v = v + 1) { ... }` when `v` is named
//!   nowhere else and the body does not write it.
//! - int argument: a call argument `(uint64_t)(uint32_t)(int32_t)x` or
//!   `(uint32_t)(int32_t)x`, the 32-bit result of a conversion to `int`
//!   (CVTTSS2SI into a 32-bit register), prints `(int32_t)x /*~*/`: the
//!   callee's parameter is likely an `int`, as a 64-bit parameter given
//!   `(int)x` would be sign-extended. Only `(unsigned)(int)x` given to a
//!   64-bit parameter compiles to the same code.
//!
//! - library name: a callee the `// assumes:` header lists as resembling
//!   one library function with a declared prototype ([`RESEMBLES`]:
//!   `sub_X ~ name (set S, prototype: N parameters)`, a match as strong as
//!   one gets without the proof of an exact match the default text needs
//!   to name it) prints as that name, `name/*~*/`. Its calls show at most
//!   the prototype's N arguments: one past them moves into a comment,
//!   `memset/*~*/(p, 0, n /*~ r9 */)`. Fewer shown stay as they are, and
//!   a variadic prototype (`N parameters and more`) trims nothing. A
//!   callee that resembles one of several functions, or that `possibly`
//!   resembles one (a weaker match, or one with no declared prototype),
//!   keeps its address name.
//! - left over argument: a register the callee's own code is proven not to
//!   use, or one holding the image's base, whose value the function read
//!   before the call (the `// assumes:` clauses [`UNREAD`] and [`BASES`])
//!   moves into a comment that names the register and the value,
//!   `sub_X(a, b /*~ not read by the callee: r8 v5 */)`. The default text
//!   keeps it: a parameter the callee ignores compiles to the same code.
//!   So does the last argument of a call through a pointer that the
//!   function compares with that very pointer, `if (v1 == sub_X) ...;
//!   (*v1)(o, sub_X)`: GCC tests for a virtual call's likely target that
//!   way and leaves its address in an argument register.
//! - stack frame: a function that lets a frame address go keeps its frame
//!   bytes as memory in the default text; this view declares the frame as
//!   one structure local whose members are the objects and slots guessed
//!   from the function's own accesses (`super::stack_objects`). Slots
//!   nothing else reaches are variables, which is no guess
//!   (`super::stack_locals`).
//!
//! - called parameter: a parameter without a type that the function calls,
//!   `(*rcx)(a, 3)`, is declared a pointer to a function,
//!   `uint64_t (*rcx)(uint64_t, uint64_t) /*~*/` (`called_parameters`).
//!   That it is one is certain; the guess is the prototype, which takes what
//!   the calls list and gives what the function reads, nothing where it
//!   ignores that, and `/*?*/ auto` where it only hands it back.
//!
//! - vtable by its form: the class layer names a table without a `_ZTV`
//!   symbol, `&Dog::vftable`, when it has the form {offset, typeinfo of the
//!   class, code...}. The `// assumes:` line says so and lists the tables;
//!   the names themselves carry no mark.
//!
//! Other layers make guesses of their own in this mode (the class layer
//! types parameters and `this`, and names a virtual call by its object's
//! static type's slot function); they hand their counts to [`apply`].

use std::collections::BTreeMap;
use std::ops::Range;

use serde_json::{Value, json};

/// The comment every guess carries.
pub const MARKER: &str = "/*~*/";

/// The `// assumes:` clause listing unnamed callees whose code resembles
/// library code: `<words> RESEMBLES: sub_X ~ name (set S), sub_Y ~ one of
/// a, b (set S)`.
pub const RESEMBLES: &str = "whose code resembles library code without an exact match (not named)";

/// The key of the class layer's `readable` object that lists the tables it
/// named as vtables because they have the form of one.
pub const ASSUMED_VTABLES: &str = "assumed_vtables";

/// The key of the type layer's object that lists the parameters it shows as
/// the objects they refer to.
pub const REFERENCES: &str = "references";

/// The `// assumes:` clause those names rest on, before their list.
const VTABLES_BY_FORM: &str = "tables of the form {offset, typeinfo of a class, code...} are the \
     classes' vtables";

/// The `// assumes:` clause on the callees whose calls hand on registers that
/// [`Candidate::PrototypeArguments`] leaves out, before their list.
const PAST_PROTOTYPE: &str = "callees that take only the parameters their debug information lists, \
     though their code does not show it";

/// The `// assumes:` clause listing the callees whose own code is proven
/// not to use argument registers their calls list, with values the
/// function read before: `<UNREAD>: sub_X r9, sub_Y r8 r9`.
pub const UNREAD: &str = "listed arguments the callee does not use, in registers read or passed on before the call (left over, or ignored by the callee)";

/// The `// assumes:` clause listing the base addresses calls list as
/// arguments that code before them read: `<BASES>: 0x180000000`.
pub const BASES: &str =
    "listed arguments that may only be left over from reading a table by its base address";

/// What the answer's `readable` object says about the marks.
pub const NOTE: &str = "--readable: each /*~*/ marks the likelier of the renderings the code \
     allows, chosen where the default text keeps the one that is exact whatever the source \
     was; /*~ ... */ holds what a guess replaced. Guesses are made on a whole function.";

/// A kind of guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Candidate {
    /// The return type the callers' reads give (`return_type`).
    InferredReturn,
    /// `void` for a function returning a value only on some paths.
    LikelyVoid,
    /// `uint8_t` for a function whose returns write only RAX's low byte.
    ByteResult,
    /// `a != b` / `a == b` for an equality compare without NaN checks.
    NoNanCompare,
    /// A parameter typed with the class its callers pass.
    ParameterClass,
    /// `this` of a function that stores one class's vtable in it.
    ConstructorClass,
    /// The first of several classes whose vtables hold the function.
    ClassCandidate,
    /// `this` of a function whose symbol names a member of the class (it
    /// may be a static member).
    MemberSymbol,
    /// `if (v == C) break; v = v + 1;` at the end of a loop as a `for`.
    CountedLoop,
    /// `(int32_t)x` for a call argument `(uint64_t)(uint32_t)(int32_t)x`.
    IntArgument,
    /// A virtual call named by the slot function of its object's static
    /// type (no class known exactly).
    VirtualTarget,
    /// The function's frame as one structure local, its objects members
    /// (`stack_objects`).
    StackFrame,
    /// A callee named by the one library function its code resembles.
    LibraryName,
    /// A virtual call's table pointer, left in an argument register by
    /// the code that finds the target, taken as no argument.
    TablePointer,
    /// A last argument the callee does not use or a base address, read by
    /// the function before the call and taken as left over.
    LeftoverArgument,
    /// No integer arguments for a System V call of floating-point ones
    /// whose integer positions are not known (`(?, /*float*/ x)`).
    NoIntegerArguments,
    /// The integer register of a Microsoft x64 position that may pass its
    /// XMM register instead (`?` in the default text).
    PositionRegister,
    /// A call argument with only its low byte written, taken as that byte
    /// (a `bool` or `char` parameter).
    ByteArgument,
    /// `this` of a function the class model places in a class without
    /// proving it (`classes::virtual_calls::proven_vtable_class`): a
    /// vtable holds it but something else may enter it too, or its symbol
    /// names the class.
    InferredThis,
    /// `float v = (*p)(..)` for a call through a pointer after which the
    /// function reads XMM0's low lane.
    FloatResult,
    /// A call without the registers it hands on past the parameters its
    /// callee's prototype lists: ` /*~ also r8, r9 */`.
    PrototypeArguments,
    /// A parameter the function calls, declared as a pointer to a function
    /// that takes what its calls list (`called_parameters`).
    CalledParameter,
}

impl Candidate {
    const ALL: [Self; 22] = [
        Self::InferredReturn,
        Self::LikelyVoid,
        Self::ByteResult,
        Self::NoNanCompare,
        Self::ParameterClass,
        Self::ConstructorClass,
        Self::ClassCandidate,
        Self::MemberSymbol,
        Self::CountedLoop,
        Self::IntArgument,
        Self::VirtualTarget,
        Self::StackFrame,
        Self::LibraryName,
        Self::TablePointer,
        Self::LeftoverArgument,
        Self::NoIntegerArguments,
        Self::PositionRegister,
        Self::ByteArgument,
        Self::InferredThis,
        Self::FloatResult,
        Self::PrototypeArguments,
        Self::CalledParameter,
    ];

    /// The key of the answer's `readable.candidates`.
    pub fn key(self) -> &'static str {
        match self {
            Self::InferredReturn => "inferred_return",
            Self::LikelyVoid => "likely_void",
            Self::ByteResult => "byte_result",
            Self::NoNanCompare => "no_nan_compare",
            Self::ParameterClass => "parameter_class",
            Self::ConstructorClass => "constructor_class",
            Self::ClassCandidate => "class_candidate",
            Self::MemberSymbol => "member_symbol",
            Self::CountedLoop => "counted_loop",
            Self::IntArgument => "int_argument",
            Self::VirtualTarget => "virtual_target",
            Self::StackFrame => "stack_frame",
            Self::LibraryName => "library_name",
            Self::TablePointer => "table_pointer",
            Self::LeftoverArgument => "leftover_argument",
            Self::NoIntegerArguments => "no_integer_arguments",
            Self::PositionRegister => "position_register",
            Self::ByteArgument => "byte_argument",
            Self::InferredThis => "inferred_this",
            Self::FloatResult => "float_result",
            Self::PrototypeArguments => "prototype_arguments",
            Self::CalledParameter => "called_parameter",
        }
    }

    /// The words of the count line.
    fn label(self) -> &'static str {
        match self {
            Self::InferredReturn => "inferred return type",
            Self::LikelyVoid => "likely void",
            Self::ByteResult => "byte result",
            Self::NoNanCompare => "compare without NaNs",
            Self::ParameterClass => "parameter class",
            Self::ConstructorClass => "constructor class",
            Self::ClassCandidate => "one of several classes",
            Self::MemberSymbol => "member symbol",
            Self::CountedLoop => "counted loop",
            Self::IntArgument => "int argument",
            Self::VirtualTarget => "virtual call target",
            Self::StackFrame => "stack frame",
            Self::LibraryName => "library name",
            Self::TablePointer => "table pointer",
            Self::LeftoverArgument => "left over argument",
            Self::NoIntegerArguments => "no integer arguments",
            Self::PositionRegister => "integer register of a position",
            Self::ByteArgument => "byte argument",
            Self::InferredThis => "inferred this class",
            Self::FloatResult => "float result",
            Self::PrototypeArguments => "arguments past a prototype",
            Self::CalledParameter => "called parameter",
        }
    }

    /// The candidate a `readable.candidates` key names.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.key() == key)
    }
}

/// The guesses made in one function's text, by kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Guesses {
    counts: BTreeMap<Candidate, usize>,
    /// The tables the text names as vtables by their form alone
    /// (`Dog::vftable (g_4038)`). The `// assumes:` line lists them; they
    /// are not marked and not counted.
    assumed_vtables: Vec<String>,
    /// The callees whose calls hand on registers past their prototype's
    /// parameters, which the text leaves out. The `// assumes:` line lists
    /// them.
    bounded_callees: Vec<String>,
    /// The parameters that are references by their type
    /// ([`Self::with_references`]).
    references: Vec<String>,
}

impl Guesses {
    pub fn add(&mut self, candidate: Candidate, count: usize) {
        if count > 0 {
            *self.counts.entry(candidate).or_default() += count;
        }
    }

    pub fn total(&self) -> usize {
        self.counts.values().sum()
    }

    pub fn count(&self, candidate: Candidate) -> usize {
        self.counts.get(&candidate).copied().unwrap_or(0)
    }

    /// The counts a `readable.candidates` (or class layer) object holds.
    pub fn from_json(value: &Value) -> Self {
        let mut guesses = Self::default();
        if let Some(object) = value.as_object() {
            guesses.assumed_vtables = object
                .get(ASSUMED_VTABLES)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|name| Some(name.as_str()?.to_owned()))
                .collect();
            for (key, count) in object {
                if let (Some(candidate), Some(count)) = (Candidate::from_key(key), count.as_u64()) {
                    guesses.add(candidate, count as usize);
                }
            }
        }
        guesses
    }

    /// These with the parameters the loaded types say are references: the
    /// `references` of a decompile answer's `types`.
    #[must_use]
    pub fn with_references(mut self, types: &Value) -> Self {
        self.references = references(types);
        self
    }

    /// `{"likely_void": 1, ...}`.
    pub fn candidates_json(&self) -> Value {
        Value::Object(
            self.counts
                .iter()
                .map(|(candidate, count)| (candidate.key().to_owned(), json!(count)))
                .collect(),
        )
    }

    /// The line printed before the declaration: `// guesses: 3 marked
    /// /*~*/ (likely void 1, compare without NaNs 2)`.
    pub fn count_line(&self) -> Option<String> {
        // The `// assumes:` line lists the callees of those.
        let unmarked = Candidate::PrototypeArguments;
        let total = self.total() - self.count(unmarked);
        if total == 0 {
            return None;
        }
        let parts: Vec<String> = self
            .counts
            .iter()
            .filter(|(candidate, _)| **candidate != unmarked)
            .map(|(candidate, count)| format!("{} {count}", candidate.label()))
            .collect();
        Some(format!(
            "// guesses: {total} marked {MARKER} ({})",
            parts.join(", ")
        ))
    }
}

/// The readable view of a function's shown text `lines` (one entry per
/// line, without newlines). `whole` says the lines are the whole function;
/// guesses are made only then. `prior` are the guesses other layers made
/// in these lines. The count line goes before the declaration.
pub fn apply(lines: &mut Vec<String>, whole: bool, prior: &Guesses) -> Guesses {
    apply_framed_with(lines, whole, prior, None, None, &[])
}

/// [`apply`] given what the function's graph says about its stack
/// ([`super::stack_floor::stack_facts`]; without it the stack keeps its
/// addresses), the entry stack offsets of slots whose stores the view left
/// out (`super::private_stores`), over which no object reaches, and the
/// convention of the function's calls with inferred arguments, for a text
/// whose `// assumes:` line no longer names it (the quiet view's).
pub fn apply_framed_with(
    lines: &mut Vec<String>,
    whole: bool,
    prior: &Guesses,
    stack: Option<&super::stack_floor::StackFacts>,
    convention: Option<crate::ir::CallConvention>,
    private_slots: &[i64],
) -> Guesses {
    let mut guesses = prior.clone();
    let written = match whole {
        true => write_references(lines, &prior.references),
        false => Vec::new(),
    };
    // No line of the function: a member read where its copy was used.
    lines.retain(|line| line.trim_start() != crate::types::present::READ_IN_PLACE);
    if whole {
        crate::types::present::wide::own_lines(lines);
        tidy_declarations(lines);
        super::low_lane::numbers(lines);
        // The stack's arrays read what a loop counts.
        guesses.add(Candidate::CountedLoop, counted_loops(lines));
        guesses.add(Candidate::InferredReturn, inferred_return(lines));
        guesses.add(Candidate::LikelyVoid, likely_void(lines));
        guesses.add(Candidate::ByteResult, byte_result(lines));
        // `mov rax, rsp` of a prologue, once no return shows what is left of
        // it.
        if stack.is_some() && lines.iter().any(|line| line.ends_with(" = rsp;")) {
            super::unread_text::drop_unread_values(lines);
        }
        if let Some(at) = declaration(lines) {
            super::stack_objects::join_buffers(lines, at);
        }
        let mut frame = false;
        if let Some(mut stack) = stack.cloned() {
            let typed;
            (stack.typed, typed) = super::stack_types::retype_locals(lines, &stack.typed);
            if let Some(at) = declaration(lines) {
                let made = super::stack_arrays::apply(lines, at, &stack, private_slots);
                frame = made.frame;
                guesses.add(Candidate::StackFrame, typed + made.guessed);
            }
        }
        let unordered = unordered_operands(lines);
        let mut compares = 0;
        for line in lines.iter_mut() {
            if let Some((text, count)) = no_nan_compares(line, &unordered) {
                *line = text;
                compares += count;
            }
        }
        guesses.add(Candidate::NoNanCompare, compares);
        let mut arguments = 0;
        for line in lines.iter_mut() {
            if let Some((text, count)) = int_arguments(line) {
                *line = text;
                arguments += count;
            }
        }
        guesses.add(Candidate::IntArgument, arguments);
        guesses.add(
            Candidate::LeftoverArgument,
            leftover_arguments(lines, convention),
        );
        guesses.add(
            Candidate::LeftoverArgument,
            compared_targets(lines, convention),
        );
        guesses.add(Candidate::LibraryName, library_names(lines));
        guesses.add(Candidate::TablePointer, table_pointers(lines, convention));
        guesses.add(Candidate::ByteArgument, byte_arguments(lines));
        guesses.add(Candidate::FloatResult, float_results(lines));
        let (count, callees) = past_prototypes(lines);
        guesses.add(Candidate::PrototypeArguments, count);
        guesses.bounded_callees = callees;
        super::unread_text::drop_unread_values(lines);
        super::unread_text::drop_last_return(lines);
        super::switch_text::as_written(lines);
        // The header says it.
        lines.retain(|line| line != crate::types::present::STATED_VOID);
        drop_joined_reads(lines);
        guesses.add(Candidate::NoIntegerArguments, no_integer_arguments(lines));
        guesses.add(
            Candidate::PositionRegister,
            position_registers(lines, convention),
        );
        for line in lines.iter_mut().filter(|line| !line.starts_with("//")) {
            recount_shown(line);
        }
        guesses.add(
            Candidate::CalledParameter,
            super::called_parameters::apply(lines),
        );
        super::fold_loads::apply(
            lines,
            stack.is_some_and(|stack| stack.entered_by_call),
            frame,
        );
    }
    for name in written {
        if let Some(at) = declaration(lines)
            && let Some(place) = parameter_place(&lines[at], &name)
            && lines[at][..place].ends_with('&')
        {
            lines[at].remove(place - 1);
        }
    }
    if let Some(line) = guesses.count_line() {
        let at = declaration(lines).unwrap_or(0);
        lines.insert(at, line);
    }
    assume(lines, VTABLES_BY_FORM, &guesses.assumed_vtables);
    assume(lines, PAST_PROTOTYPE, &guesses.bounded_callees);
    guesses
}

/// The parameters the type layer's object `types` lists as references.
pub(crate) fn references(types: &Value) -> Vec<String> {
    (types[REFERENCES].as_array().into_iter().flatten())
        .filter_map(|name| Some(name.as_str()?.to_owned()))
        .collect()
}

/// Writes `T &name` in the declaration for each of `references` whose type
/// has another spelling, `Box<int>::reference name`: every pass over the text
/// reads there which names are objects of the caller's and not values of the
/// function's own. The names it did so for; [`apply_framed_with`] takes the
/// `&` out again.
pub(super) fn write_references(lines: &mut [String], references: &[String]) -> Vec<String> {
    let Some(at) = declaration(lines) else {
        return Vec::new();
    };
    let mut written = Vec::new();
    for name in references {
        if let Some(place) = parameter_place(&lines[at], name)
            && !lines[at][..place].ends_with('&')
        {
            lines[at].insert(place, '&');
            written.push(name.clone());
        }
    }
    written
}

/// Where the declaration `header` names the parameter `name`: a word before
/// what ends a parameter.
fn parameter_place(header: &str, name: &str) -> Option<usize> {
    let ranges = code_ranges(header);
    let open = header.find('(')?;
    identifier_places(header, name, &ranges)
        .into_iter()
        .rfind(|&at| at > open && header[at + name.len()..].starts_with([',', ')']))
}

/// Takes the notes on registers a call hands on past its callee's prototype
/// (`crate::types::present::BEYOND`) out of `lines`: how many there were, and
/// the callees they name.
fn past_prototypes(lines: &mut [String]) -> (usize, Vec<String>) {
    let mut count = 0;
    let mut callees: Vec<String> = Vec::new();
    for line in lines.iter_mut().filter(|line| !line.starts_with("//")) {
        while let Some(at) = line.find(crate::types::present::BEYOND) {
            let Some(end) = line[at..].find(" */").map(|end| at + end) else {
                break;
            };
            count += 1;
            let callee = line[at..end].split_once(" of ").map(|(_, name)| name);
            if let Some(callee) = callee.filter(|&name| !callees.iter().any(|known| known == name))
            {
                callees.push(callee.to_owned());
            }
            let from = line[..at].trim_end().len();
            line.replace_range(from..end + " */".len(), "");
        }
    }
    (count, callees)
}

/// Say in the `// assumes:` line what `clause` says of each of `names` (the
/// tables the text names as vtables by their form): at the end of the one the
/// text has, or in a line of its own before the count of guesses, or the
/// declaration, or a page's first line.
fn assume(lines: &mut Vec<String>, clause: &str, names: &[String]) {
    if names.is_empty() {
        return;
    }
    let clause = format!("{clause}: {}", names.join(", "));
    let declared = declaration(lines);
    let head = declared.unwrap_or(lines.len());
    if let Some(line) = lines[..head]
        .iter_mut()
        .find(|line| line.starts_with("// assumes: "))
    {
        line.push_str("; ");
        line.push_str(&clause);
        return;
    }
    let end = declared.unwrap_or(0);
    let at = lines[..end]
        .iter()
        .position(|line| line.starts_with("// guesses: "))
        .unwrap_or(end);
    lines.insert(at, format!("// assumes: {clause}"));
}

/// [`apply`] to the `pseudocode` of a decompile answer, after every other
/// layer: the guesses of the class layer come from `classes.readable`.
/// Adds the answer's `readable` object.
pub fn apply_answer(answer: &mut Value) {
    apply_answer_framed(answer, None, None, &[]);
}

/// Whether a decompile answer holds the whole text of its function.
pub fn is_whole(answer: &Value) -> bool {
    answer["offset"].as_u64().unwrap_or(0) == 0
        && answer.get("next_offset").is_none_or(Value::is_null)
        && answer["complete_text"] != false
}

/// [`apply_answer`] given what the graph says about the stack and what else [`apply_framed_with`] takes.
pub fn apply_answer_framed(
    answer: &mut Value,
    stack: Option<&super::stack_floor::StackFacts>,
    convention: Option<crate::ir::CallConvention>,
    private_slots: &[i64],
) {
    let Some(text) = answer["pseudocode"].as_str() else {
        return;
    };
    let whole = is_whole(answer);
    let prior =
        Guesses::from_json(&answer["classes"]["readable"]).with_references(&answer["types"]);
    let mut lines: Vec<String> = text.split_terminator('\n').map(str::to_owned).collect();
    let guesses = apply_framed_with(&mut lines, whole, &prior, stack, convention, private_slots);
    if !lines
        .iter()
        .map(String::as_str)
        .eq(text.split_terminator('\n'))
    {
        let mut out = String::with_capacity(text.len() + 64);
        for line in &lines {
            out.push_str(line);
            out.push('\n');
        }
        answer["pseudocode"] = json!(out);
    }
    if answer.is_object() {
        let mut readable = json!({
            "guesses": guesses.total(),
            "candidates": guesses.candidates_json(),
            "marker": MARKER,
            "note": NOTE,
        });
        if !whole {
            readable["page"] = json!(
                "this page is part of a longer function: no guesses are made on it; ask for \
                 the whole function (a larger max_bytes) to see them"
            );
        }
        answer["readable"] = readable;
    }
}

/// What a named callee's prototype declares: its fixed parameters, and
/// whether it takes more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Declared {
    parameters: usize,
    variadic: bool,
}

/// `N parameters`, `1 parameter`, either followed by ` and more`.
fn declared(text: &str) -> Option<Declared> {
    let (text, variadic) = match text.strip_suffix(" and more") {
        Some(text) => (text, true),
        None => (text, false),
    };
    let (count, word) = text.split_once(' ')?;
    let parameters: usize = count.parse().ok()?;
    let expected = if parameters == 1 {
        "parameter"
    } else {
        "parameters"
    };
    (word == expected).then_some(Declared {
        parameters,
        variadic,
    })
}

/// The callees the `// assumes:` header says resemble exactly one library
/// function with a declared prototype, as (address name, library name,
/// prototype).
fn resembling(lines: &[String]) -> Vec<(String, String, Declared)> {
    let Some(header) = lines
        .iter()
        .find_map(|line| line.strip_prefix("// assumes: "))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for clause in header.split("; ") {
        let Some(list) = clause
            .split_once(RESEMBLES)
            .and_then(|(_, list)| list.strip_prefix(": "))
        else {
            continue;
        };
        // `sub_X ~ name (set S)` entries; `one of` lists are skipped.
        let mut rest = list;
        while let Some((callee, after)) = rest.split_once(" ~ ") {
            let Some((what, tail)) = after.split_once(" (set ") else {
                break;
            };
            let Some(close) = tail.find(')') else {
                break;
            };
            let callee = callee.trim_start_matches(", ");
            let prototype = tail[..close]
                .split_once(", prototype: ")
                .and_then(|(_, text)| declared(text));
            if let Some(prototype) = prototype
                && callee.starts_with("sub_")
                && callee.bytes().all(ident_byte)
                && !what.is_empty()
                && what.bytes().all(ident_byte)
                && !what.as_bytes()[0].is_ascii_digit()
            {
                out.push((callee.to_owned(), what.to_owned(), prototype));
            }
            rest = &tail[close + 1..];
        }
    }
    out
}

/// The call of `line` whose name ends before `open`, its arguments past
/// the `parameters` a prototype declares moved into a comment
/// (`f(a, b /*~ c, d */)`). `None` where there is no call, no argument
/// past them, or one that cannot move into a comment. Nor where one past
/// them is a value an XMM register passes (`/*double*/ v1`): System V
/// lists those after the integer ones, so a spurious integer argument
/// would push a real one past the count.
fn trimmed_call(line: &str, open: usize, parameters: usize) -> Option<String> {
    if line.as_bytes().get(open) != Some(&b'(') {
        return None;
    }
    let ranges = code_ranges(line);
    let close = closing(line, open, &ranges)?;
    let shown = arguments(line, open, close, &ranges);
    if shown.len() <= parameters || shown.iter().any(|argument| argument.is_empty()) {
        return None;
    }
    if shown[parameters..]
        .iter()
        .any(|argument| xmm_passed(argument))
    {
        return None;
    }
    let past: Vec<String> = shown[parameters..]
        .iter()
        .map(|argument| without_notes(argument))
        .collect();
    if past.iter().any(|argument| !commentable(argument)) {
        return None;
    }
    let kept = shown[..parameters].join(", ");
    let space = if kept.is_empty() { "" } else { " " };
    Some(format!(
        "{}({kept}{space}/*~ {} */{}",
        &line[..open],
        past.join(", "),
        &line[close..]
    ))
}

/// Whether a call's argument is one an XMM register passes: the text
/// labels it `/*float*/`, `/*double*/` or with the register's name.
fn xmm_passed(argument: &str) -> bool {
    let Some(label) = argument
        .trim_start()
        .strip_prefix("/*")
        .and_then(|rest| rest.split_once("*/"))
        .map(|(label, _)| label)
    else {
        return false;
    };
    matches!(label, "float" | "double")
        || label
            .strip_prefix("xmm")
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// Name the callees [`resembling`] lists, `name/*~*/`, in the code of
/// every line but the header, their calls trimmed to the arguments the
/// prototype declares ([`trimmed_call`]); a name the function already
/// uses is left alone. Returns the number of callees named.
fn library_names(lines: &mut [String]) -> usize {
    let mut named = 0;
    for (callee, name, prototype) in resembling(lines) {
        let used = lines.iter().any(|line| {
            !line.starts_with("//")
                && !identifier_places(line, &name, &code_ranges(line)).is_empty()
        });
        if used {
            continue;
        }
        let mut found = false;
        for line in lines.iter_mut().filter(|line| !line.starts_with("//")) {
            let places = identifier_places(line, &callee, &code_ranges(line));
            for &at in places.iter().rev() {
                let shown = format!("{name}{MARKER}");
                line.replace_range(at..at + callee.len(), &shown);
                found = true;
                if !prototype.variadic
                    && let Some(text) = trimmed_call(line, at + shown.len(), prototype.parameters)
                {
                    *line = text;
                }
            }
        }
        named += usize::from(found);
    }
    named
}

/// Move the last argument of each call `(*T)(..., C)` whose pointer `T` the
/// function compares with the name `C` (`T == C` or `T != C`) into a
/// comment. A callback handed the default it was compared with compiles to
/// the same code, which is why the default text keeps it. Returns the
/// number of calls changed.
fn compared_targets(lines: &mut [String], convention: Option<crate::ir::CallConvention>) -> usize {
    // (T, C) of every such comparison.
    let mut compared: Vec<(String, String)> = Vec::new();
    for line in lines.iter().filter(|line| !line.starts_with("//")) {
        let ranges = code_ranges(line);
        for operator in [" == ", " != "] {
            for (at, _) in line.match_indices(operator) {
                if !in_code(&ranges, at) {
                    continue;
                }
                let start = line[..at]
                    .bytes()
                    .rposition(|byte| !ident_byte(byte))
                    .map_or(0, |at| at + 1);
                let after = &line[at + operator.len()..];
                let end = after
                    .bytes()
                    .position(|byte| !ident_byte(byte))
                    .unwrap_or(after.len());
                let (pointer, constant) = (&line[start..at], &after[..end]);
                let name = |text: &str| !text.is_empty() && !text.as_bytes()[0].is_ascii_digit();
                // Both whole operands: `*v1 == x` and `v1 == x[2]` are not.
                let whole = line[..start].ends_with(['(', ' '])
                    && matches!(after.as_bytes().get(end), None | Some(b')' | b' ' | b';'));
                if name(pointer) && name(constant) && whole {
                    compared.push((pointer.to_owned(), constant.to_owned()));
                }
            }
        }
    }
    if compared.is_empty() {
        return 0;
    }
    let Some(registers) = convention
        .or_else(|| header_convention(&lines.join("\n")))
        .map(argument_registers)
    else {
        return 0;
    };
    let mut changed = 0;
    for line in lines.iter_mut().filter(|line| !line.starts_with("//")) {
        for (pointer, constant) in &compared {
            let callee = format!("(*{pointer})(");
            let Some(at) = line.find(&callee) else {
                continue;
            };
            let open = at + callee.len() - 1;
            let ranges = code_ranges(line);
            if !in_code(&ranges, open) {
                continue;
            }
            let Some(close) = closing(line, open, &ranges) else {
                continue;
            };
            let shown = arguments(line, open, close, &ranges);
            let kept = shown.len() - 1;
            let last = without_notes(shown[kept]);
            let Some(register) = registers
                .get(kept)
                .filter(|_| kept > 0 && last.trim() == constant && !xmm_passed(shown[kept]))
            else {
                continue;
            };
            let text = format!(
                "{}({} /*~ left over: {register} {constant} */{}",
                &line[..open],
                shown[..kept].join(", "),
                &line[close..]
            );
            *line = text;
            changed += 1;
        }
    }
    changed
}

/// Move the last arguments the header's [`UNREAD`] and [`BASES`] clauses
/// name into a comment at each call that lists them (see the module's
/// documentation). An argument that is itself a call stays, and so does
/// everything before it. Returns the number of calls changed.
fn leftover_arguments(
    lines: &mut [String],
    convention: Option<crate::ir::CallConvention>,
) -> usize {
    let Some(header) = lines
        .iter()
        .find_map(|line| line.strip_prefix("// assumes: "))
        .map(|header| header.trim_end_matches('.').to_owned())
    else {
        return 0;
    };
    let list = |clause: &str| {
        header
            .split("; ")
            .find_map(|part| {
                part.split_once(clause)
                    .and_then(|(_, list)| list.strip_prefix(": "))
            })
            .unwrap_or("")
            .to_owned()
    };
    let (unread, bases) = (list(UNREAD), list(BASES));
    if unread.is_empty() && bases.is_empty() {
        return 0;
    }
    let Some(registers) = convention
        .or_else(|| header_convention(&lines.join("\n")))
        .map(argument_registers)
    else {
        return 0;
    };
    let unread: Vec<(&str, Vec<&str>)> = unread
        .split(", ")
        .filter_map(|entry| {
            let mut words = entry.split(' ');
            Some((words.next()?, words.collect()))
        })
        .collect();
    let bases: Vec<&str> = bases.split(", ").filter(|base| !base.is_empty()).collect();
    let mut changed = 0;
    for line in lines.iter_mut().filter(|line| !line.starts_with("//")) {
        if !unread
            .iter()
            .map(|(callee, _)| callee)
            .chain(&bases)
            .any(|word| line.contains(word))
        {
            continue;
        }
        // From the last bracket back: what a change moves lies after it.
        for open in (1..line.len()).rev() {
            if line.as_bytes()[open] != b'(' {
                continue;
            }
            let ranges = code_ranges(line);
            let before = line.as_bytes()[open - 1];
            if !in_code(&ranges, open)
                || !(before == b')' || (ident_byte(before) && !keyword_before(line, open)))
            {
                continue;
            }
            let Some(close) = closing(line, open, &ranges) else {
                continue;
            };
            let start = line[..open]
                .bytes()
                .rposition(|byte| !ident_byte(byte) && byte != b':')
                .map_or(0, |at| at + 1);
            let named = unread
                .iter()
                .find(|(callee, _)| *callee == &line[start..open])
                .map(|(_, registers)| registers);
            let shown = arguments(line, open, close, &ranges);
            let last = |wanted: &dyn Fn(&str, &str, &str) -> bool| {
                shown
                    .iter()
                    .enumerate()
                    .rev()
                    .take_while(|&(index, argument)| {
                        let value = without_notes(argument);
                        let value = value.trim();
                        registers
                            .get(index)
                            .is_some_and(|register| wanted(register, value, argument))
                            && !xmm_passed(argument)
                            && !value.is_empty()
                            && value != "?"
                            && commentable(value)
                    })
                    .count()
            };
            let unread = last(&|register, _, _| {
                named.is_some_and(|registers| registers.contains(&register))
            });
            // An image the loader moves names its base, with the address in a
            // comment.
            let base = last(&|_, value, argument| {
                bases.contains(&value)
                    || value == "(uint64_t)&__ImageBase"
                        && bases
                            .iter()
                            .any(|base| argument.contains(&format!("/* {base} */")))
            });
            let (count, reason) = if unread >= base {
                (unread, "not read by the callee")
            } else {
                (base, "left over")
            };
            if count == 0 {
                continue;
            }
            let kept = shown.len() - count;
            let moved: Vec<String> = shown
                .iter()
                .enumerate()
                .skip(kept)
                .map(|(index, argument)| {
                    format!("{} {}", registers[index], without_notes(argument).trim())
                })
                .collect();
            let list = shown[..kept].join(", ");
            let space = if list.is_empty() { "" } else { " " };
            let text = format!(
                "{}({list}{space}/*~ {reason}: {} */{}",
                &line[..open],
                moved.join(", "),
                &line[close..]
            );
            *line = text;
            changed += 1;
        }
    }
    changed
}

/// Whether `text` is a name.
fn plain_name(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(ident_byte) && !text.as_bytes()[0].is_ascii_digit()
}

/// What a call passes for the object `place` of the text is, where the place
/// is one the function's own values fix: a variable, with or without a
/// conversion to a structure (`((struct S *)v2)`, passed as `v2`).
fn converted_object(place: &str) -> Option<&str> {
    let inner = place
        .strip_prefix("((struct ")
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|rest| rest.split_once(" *)"))
        .filter(|(name, _)| !name.contains(['(', ')', '"']))
        .map(|(_, object)| object);
    inner.or(Some(place)).filter(|object| plain_name(object))
}

/// Whether `text` is a member at a fixed offset from one variable,
/// `p->a.b`: no load but the member's own.
fn member_place(text: &str) -> bool {
    let Some((base, path)) = text.split_once("->") else {
        return false;
    };
    plain_name(base) && path.split('.').all(plain_name)
}

/// Whether `text` is an address at a fixed offset from one variable,
/// `rdi + 0x248`.
fn offset_address(text: &str) -> bool {
    text.split_once(" + 0x").is_some_and(|(base, offset)| {
        plain_name(base)
            && !offset.is_empty()
            && offset.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

/// The table a line loads from an object's first field, and the object as a
/// call passes it: `uint64_t *T = *(uint64_t **)E;` or, of an object with a
/// type, `= E->__vftable;`, and of an object in another, `= p->m.__vftable;`
/// or `= p->m;`, passed as `&p->m`. The table may be declared before
/// (`T = E->__vftable;`).
fn table_load(line: &str) -> Option<(&str, String)> {
    let line = line.trim_start().strip_suffix(';')?;
    let line = line.strip_prefix("uint64_t *").unwrap_or(line);
    let (table, value) = line.split_once(" = ")?;
    if !plain_name(table) {
        return None;
    }
    if let Some(object) = value.strip_prefix("*(uint64_t **)") {
        let object = match object
            .strip_prefix('(')
            .and_then(|inner| inner.strip_suffix(')'))
        {
            Some(inner) if closing(object, 0, &code_ranges(object)) == Some(object.len() - 1) => {
                inner
            }
            _ => object,
        }
        .trim();
        // The object is a plain register or variable: one read from
        // memory (`h->o`, `r8[0x21]`) may be read again after a store or
        // call that changes it, so the same text need not be the same
        // object. The address of a member is no such read.
        // `vftable` is what the text calls the first field of a class.
        let object = object
            .strip_prefix('&')
            .and_then(|field| field.strip_suffix("->vftable"))
            .unwrap_or(object);
        return (plain_name(object)
            || object.strip_prefix('&').is_some_and(member_place)
            || offset_address(object))
        .then(|| (table, object.to_owned()));
    }
    if let Some(place) = value.strip_suffix("->__vftable") {
        return converted_object(place).map(|object| (table, object.to_owned()));
    }
    let place = value.strip_suffix(".__vftable").unwrap_or(value);
    member_place(place).then(|| (table, format!("&{place}")))
}

/// The tables the function loads from an object ([`table_load`]), with the
/// lines on which both the table and `E` still are what they were at the
/// load: all of them where neither is assigned again, or else those after the
/// load that run right after it, one by one, as far as nothing assigns
/// them.
fn loaded_tables(lines: &[String]) -> Vec<Table> {
    let mut out: Vec<Table> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.starts_with("//"))
        .filter_map(|(at, line)| {
            let (name, object) = table_load(line)?;
            Some(Table {
                name: name.to_owned(),
                object,
                lines: at..lines.len(),
            })
        })
        .collect();
    // Neither the table nor what the object text names is assigned again
    // (a loop could load the table from one object and pass another).
    let assigned = |name: &str| {
        let assignment = format!("{name} = ");
        lines.iter().any(|line| {
            let ranges = code_ranges(line);
            identifier_places(line, name, &ranges)
                .into_iter()
                .any(|at| line[at..].starts_with(&assignment) && !line[..at].ends_with('*'))
        })
    };
    out.retain_mut(|loaded| {
        let load = loaded.lines.start;
        let table = &loaded.name;
        // Of a member's address, the pointer it is made from.
        let object = loaded.object.trim_start_matches('&');
        let object = object.split("->").next().unwrap_or(object);
        let object = object.split(" + ").next().unwrap_or(object);
        let declared = lines
            .iter()
            .filter(|line| line.contains(&format!("*{table} = ")))
            .count();
        let single = declared == 1 && !assigned(table);
        // One name for several tables holds this one until the next.
        let held = if single {
            Some(0..lines.len())
        } else {
            lines_after(lines, load, table)
        };
        let Some(held) = held else {
            return false;
        };
        let stored = format!("{object} = ");
        // `uint64_t *v1 = g;`, the one definition of a pointer variable, is
        // no second assignment; `*v1 = x;` is a store through it.
        let defines = |before: &str| {
            before
                .trim_start()
                .strip_suffix(" *")
                .is_some_and(|name| !name.is_empty() && name.bytes().all(ident_byte))
        };
        let defined = lines
            .iter()
            .filter(|line| {
                line.split_once(&stored)
                    .is_some_and(|(before, _)| defines(before))
            })
            .count();
        let once = defined <= 1
            && identifiers(object).iter().all(|name| !assigned(name))
            && !lines.iter().any(|line| {
                let ranges = code_ranges(line);
                line.match_indices(&stored).any(|(at, _)| {
                    in_code(&ranges, at)
                        && !line[..at].bytes().next_back().is_some_and(ident_byte)
                        && !defines(&line[..at])
                })
            });
        let kept = if once {
            Some(0..lines.len())
        } else {
            lines_after(lines, load, object)
        };
        let Some(kept) = kept else {
            return false;
        };
        loaded.lines = held.start.max(kept.start)..held.end.min(kept.end);
        !loaded.lines.is_empty()
    });
    out
}

/// A table a function loads from an object ([`loaded_tables`]).
struct Table {
    name: String,
    object: String,
    /// Where `object` still names what the table was loaded from.
    lines: Range<usize>,
}

/// The lines after line `load` that run one after the other from it, up to
/// and with the first that may give the variable `name` another value or
/// that something else runs before or after: what that line reads is still
/// the old value. None where `name` is no variable of the text's own
/// (`v2`), or one read by its address.
fn lines_after(lines: &[String], load: usize, name: &str) -> Option<Range<usize>> {
    let own = name.strip_prefix('v').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    });
    let address = format!("&{name}");
    if !own
        || super::unread_text::of_program(lines, name)
        || lines.iter().any(|line| {
            line.match_indices(&address).any(|(at, _)| {
                !line[at + address.len()..]
                    .bytes()
                    .next()
                    .is_some_and(ident_byte)
            })
        })
    {
        return None;
    }
    let mut end = load + 1;
    while let Some(line) = lines.get(end) {
        let text = line.trim();
        // A loop's test runs again, after the body.
        if text.starts_with(['}', '{'])
            || text.ends_with(':')
            || ["while", "for", "do", "case", "default"]
                .iter()
                .any(|word| {
                    text.strip_prefix(word)
                        .is_some_and(|rest| !rest.bytes().next().is_some_and(ident_byte))
                })
        {
            break;
        }
        end += 1;
        let ranges = code_ranges(line);
        let assigns = identifier_places(line, name, &ranges)
            .into_iter()
            .any(|at| {
                let rest = line[at + name.len()..].trim_start();
                rest.starts_with('=') && !rest.starts_with("==")
            });
        // Inside an `if` the lines run after what stands before it. What a
        // comment behind a statement says ends no line.
        let text = ranges.last().map_or("", |last| line[..last.end].trim());
        let goes_on = text.ends_with(';') || text.starts_with("if (") && text.ends_with('{');
        if assigns || !goes_on {
            break;
        }
    }
    (end > load + 1).then_some(load + 1..end)
}

/// The identifiers of an expression's text.
fn identifiers(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if ident_byte(bytes[at]) {
            let start = at;
            while at < bytes.len() && ident_byte(bytes[at]) {
                at += 1;
            }
            if !bytes[start].is_ascii_digit() {
                out.push(&text[start..at]);
            }
        } else {
            at += 1;
        }
    }
    out
}

/// The x86-64 convention an `// assumes:` line names for the function's
/// calls with inferred arguments; none where it names neither, or both.
pub fn header_convention(text: &str) -> Option<crate::ir::CallConvention> {
    use crate::ir::CallConvention;
    let header = text
        .lines()
        .find_map(|line| line.strip_prefix("// assumes: "))?;
    let microsoft = header.contains("microsoft_x64 at ");
    let sysv = header.contains("sysv_amd64 at ");
    match (microsoft, sysv) {
        (true, false) => Some(CallConvention::MicrosoftX64),
        (false, true) => Some(CallConvention::SysvAmd64),
        _ => None,
    }
}

/// The integer argument registers of an x86-64 convention, in order.
fn argument_registers(convention: crate::ir::CallConvention) -> &'static [&'static str] {
    match convention {
        crate::ir::CallConvention::MicrosoftX64 => &["rcx", "rdx", "r8", "r9"],
        crate::ir::CallConvention::SysvAmd64 => &["rdi", "rsi", "rdx", "rcx", "r8", "r9"],
        _ => &[],
    }
}

/// The readable guess that a virtual call does not pass the table its
/// target is loaded from: in `(*T[k])(o, a, T, ...)` (or `(**T)(...)`,
/// slot 0), with `T` loaded from
/// `o`'s first field, and in `o->__vftable->name(o, a, T, ...)`, `T` and every argument after it move into a comment,
/// `(*T[k])(o, a /*~ not passed: table pointer T, ... */)`, when what
/// follows `T` is only `?` or the entry value of each position's own
/// register (a value the function set past `T` makes `T` an argument),
/// by the convention of the function's calls (`convention`, or the one its
/// `// assumes:` line names). The code that
/// finds the target left `T` in a free argument register; a callee taking
/// an argument there would have kept the compiler from using it. An ops
/// table passed on purpose (`o->ops->run(o, o->ops)`) compiles to the same
/// code, which is why the default text keeps it. Returns the number of
/// calls changed.
fn table_pointers(lines: &mut [String], convention: Option<crate::ir::CallConvention>) -> usize {
    let Some(registers) = convention
        .or_else(|| header_convention(&lines.join("\n")))
        .map(argument_registers)
    else {
        return 0;
    };
    let tables = loaded_tables(lines);
    let mut changed = 0;
    for table in &tables {
        for line in lines[table.lines.clone()]
            .iter_mut()
            .filter(|line| !line.starts_with("//"))
        {
            let mut from = 0;
            while let Some(text) =
                table_call(line, &table.name, &table.object, registers, &mut from)
            {
                *line = text;
                changed += 1;
            }
        }
    }
    changed
}

/// The end of `(*T[k])`, slot k, or `(**T)`, slot 0, with `T` at `at`.
fn slot_called(line: &str, at: usize, table: &str, ranges: &[Range<usize>]) -> Option<usize> {
    let slot_zero = line[..at].ends_with("(**");
    let close = closing(line, if slot_zero { at - 3 } else { at - 2 }, ranges)?;
    let inner = &line[at + table.len()..close];
    let indexed = if slot_zero {
        inner.is_empty()
    } else {
        inner.len() > 2
            && inner.starts_with('[')
            && inner.ends_with(']')
            && inner[1..inner.len() - 1]
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b'x')
    };
    indexed.then_some(close + 1)
}

/// [`table_pointers`] on the first call through `table` in `line` at or
/// after `*from` that passes it; `*from` moves past each call looked at.
fn table_call(
    line: &str,
    table: &str,
    object: &str,
    registers: &[&str],
    from: &mut usize,
) -> Option<String> {
    // `o->__vftable->name(`, `((struct S *)o)->__vftable->name(` and, for
    // an object in another, `p->m.__vftable->name(`.
    const NAMED: &str = "__vftable->";
    let receives = |at: usize| {
        let before = &line[..at];
        if let Some(member) = object.strip_prefix('&') {
            return before
                .strip_suffix('.')
                .and_then(|before| before.strip_suffix(member))
                .is_some_and(|before| {
                    !before.ends_with(|c: char| {
                        c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '>')
                    })
                });
        }
        let Some(before) = before.strip_suffix("->") else {
            return false;
        };
        let place = match before.strip_suffix(')') {
            Some(inner) => inner.rfind("((struct ").map_or("", |open| &before[open..]),
            None => {
                let from = before
                    .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .map_or(0, |at| at + 1);
                // A member of something else is another object.
                if before[..from].ends_with(['.', '>']) {
                    ""
                } else {
                    &before[from..]
                }
            }
        };
        converted_object(place) == Some(object)
    };
    loop {
        let ranges = code_ranges(line);
        let (at, named) = identifier_places(line, table, &ranges)
            .into_iter()
            .filter(|&at| line[..at].ends_with("(*") || line[..at].ends_with("(**"))
            .map(|at| (at, false))
            .chain(
                line.match_indices(NAMED)
                    .map(|(at, _)| at)
                    .filter(|&at| in_code(&ranges, at) && receives(at))
                    .map(|at| (at, true)),
            )
            .filter(|&(at, _)| at >= *from)
            .min()?;
        let open = if named {
            let name = at + NAMED.len();
            *from = name;
            let length = line[name..].bytes().take_while(|b| ident_byte(*b)).count();
            (length > 0).then_some(name + length)
        } else {
            *from = at + table.len();
            slot_called(line, at, table, &ranges)
        };
        let Some(open) = open.filter(|&open| line.as_bytes().get(open) == Some(&b'(')) else {
            continue;
        };
        let Some(close) = closing(line, open, &ranges) else {
            continue;
        };
        let shown = arguments(line, open, close, &ranges);
        let plain: Vec<String> = shown
            .iter()
            .map(|argument| without_notes(argument))
            .collect();
        let Some(position) = plain.iter().position(|argument| argument.trim() == table) else {
            continue;
        };
        // After the table only `?`, or the entry value of the position's
        // own register, handed on: a value the function set there (another
        // register's value moved in, say) is an argument, and so is the
        // table.
        let handed_on = |index: usize, argument: &str| {
            let argument = argument.trim();
            argument == "?" || registers.get(index).is_some_and(|own| *own == argument)
        };
        if position == 0
            || !plain[..position]
                .iter()
                .any(|argument| argument.trim() == object)
            || !plain
                .iter()
                .enumerate()
                .skip(position + 1)
                .all(|(index, argument)| handed_on(index, argument))
        {
            continue;
        }
        let kept = shown[..position].join(", ");
        // The registers that may pass more (`v1 /* r8=1? */`) stay named.
        let noted = shown
            .last()
            .and_then(|last| last.rsplit_once("/* "))
            .and_then(|(_, note)| note.strip_suffix("? */"))
            .map(|note| format!("{note}?"));
        let past = plain[position + 1..]
            .iter()
            .map(|argument| argument.trim().to_owned())
            .chain(noted)
            .map(|argument| format!(", {argument}"))
            .collect::<String>();
        return Some(format!(
            "{}({kept} /*~ not passed: table pointer {table}{past} */{}",
            &line[..open],
            &line[close..]
        ));
    }
}

/// How many arguments the call whose list `line` opens at `open` shows with
/// a value: not a `?`, and not the registers a note names as only possible
/// (`f(v1 /* rdx=2? */)`). None where the list cannot be told. Every note
/// that says how many a call shows has its number from here.
pub(crate) fn shown_arguments(line: &str, open: usize) -> Option<usize> {
    let ranges = code_ranges(line);
    if line.as_bytes().get(open) != Some(&b'(') || !in_code(&ranges, open) {
        return None;
    }
    let close = closing(line, open, &ranges)?;
    let shown = arguments(line, open, close, &ranges)
        .into_iter()
        .filter(|argument| {
            let value = without_notes(argument);
            !matches!(value.trim(), "" | "?")
        })
        .count();
    Some(shown)
}

/// Where the list that the `)` at `close` of `line` ends begins.
pub(crate) fn opening(line: &str, close: usize) -> Option<usize> {
    let ranges = code_ranges(line);
    (0..close)
        .rev()
        .filter(|&open| line.as_bytes()[open] == b'(' && in_code(&ranges, open))
        .find(|&open| closing(line, open, &ranges) == Some(close))
}

/// The note on a call that shows fewer arguments than its function has
/// `parameters` (`4 parameters`); the one that gives no number where `shown`
/// is not known or not fewer.
pub(crate) fn shows_fewer(parameters: &str, shown: Option<usize>) -> String {
    let count = parameters.split(' ').next().and_then(|n| n.parse().ok());
    match shown.zip(count) {
        Some((shown, count)) if shown < count => {
            format!("/* the prototype has {parameters}; the call shows {shown} */")
        }
        _ => format!("/* {} */", crate::types::present::UNCHECKED),
    }
}

/// Counts anew what the calls of `line` show where a note says how many that
/// are: a guess may have taken an argument out of the list, or put one in.
fn recount_shown(line: &mut String) {
    const NOTE: &str = "/* the prototype has ";
    let mut from = 0;
    while let Some(at) = line[from..].find(NOTE).map(|at| from + at) {
        from = at + NOTE.len();
        let Some(end) = line[at..].find("*/").map(|end| at + end + 2) else {
            return;
        };
        let note = &line[from..end];
        let Some((parameters, _)) = note.split_once("; the call shows ") else {
            continue;
        };
        let ranges = code_ranges(line);
        // The list ends before the note, or before other notes.
        let close = line[..at]
            .char_indices()
            .rev()
            .find(|&(place, c)| in_code(&ranges, place) && !c.is_whitespace())
            .filter(|&(_, c)| c == ')')
            .map(|(place, _)| place);
        let shown = close
            .and_then(|close| opening(line, close))
            .and_then(|open| shown_arguments(line, open));
        let note = shows_fewer(parameters, shown);
        line.replace_range(at..end, &note);
    }
}

/// The readable guess of which register a Microsoft x64 position whose
/// callee may read either passes: a `?` in a call's list, not its last
/// argument, at position `i` (of the first four) becomes the register the
/// function's own code reads as its parameter there, outside the call,
/// with the other one it may be instead: `rdx/*~ or xmm1 */` where it
/// reads RDX and not XMM1, `/*xmm1*/ xmm1/*~ or rdx */` where it reads
/// XMM1 and not RDX. Where it reads both or neither, nothing tells, and
/// the `?` stays: what else the call passes and what the function returns
/// say nothing of it (an integer context passed next to a float, an
/// integer result converted to a double). In a Microsoft x64 text a `?`
/// before another argument is only ever such a position
/// (`calls::RecoveredCall::undecided_positions`): both registers hold the
/// value this function received there on every path. A last `?` may also
/// stand for further arguments and is left as it is. Runs after
/// [`table_pointers`], whose comments hold what they moved. Returns the
/// number of positions changed.
fn position_registers(
    lines: &mut [String],
    convention: Option<crate::ir::CallConvention>,
) -> usize {
    use crate::ir::CallConvention;
    if convention.or_else(|| header_convention(&lines.join("\n")))
        != Some(CallConvention::MicrosoftX64)
    {
        return 0;
    }
    let registers = argument_registers(CallConvention::MicrosoftX64);
    // Which register of each position the function's own code reads as a
    // parameter, outside the call: the only evidence of what it received
    // there. Reading neither or both leaves the `?`.
    let Some(at) = declaration(lines) else {
        return 0;
    };
    let reads = |name: &str| {
        lines[at + 1..]
            .iter()
            .filter(|line| !line.starts_with("//"))
            .any(|line| !identifier_places(line, name, &code_ranges(line)).is_empty())
    };
    let read: Vec<(bool, bool)> = (0..registers.len())
        .map(|index| (reads(registers[index]), reads(&format!("xmm{index}"))))
        .collect();
    let mut changed = 0;
    for line in lines.iter_mut().filter(|line| !line.starts_with("//")) {
        let ranges = code_ranges(line);
        let bytes = line.as_bytes();
        // The places of the `?`s to change, with their positions.
        let mut places: Vec<(usize, usize)> = Vec::new();
        for open in 1..bytes.len() {
            let before = bytes[open - 1];
            if bytes[open] != b'('
                || !in_code(&ranges, open)
                || !(before == b')' || (ident_byte(before) && !keyword_before(line, open)))
            {
                continue;
            }
            let Some(close) = closing(line, open, &ranges) else {
                continue;
            };
            let shown = arguments(line, open, close, &ranges);
            for (index, argument) in shown.iter().enumerate().take(shown.len() - 1) {
                if index < registers.len() && *argument == "?" {
                    let at = argument.as_ptr() as usize - line.as_ptr() as usize;
                    places.push((at, index));
                }
            }
        }
        places.sort_unstable();
        places.dedup();
        for &(at, index) in places.iter().rev() {
            let integer = registers[index];
            let xmm = format!("xmm{index}");
            let float = match read[index] {
                (false, true) => true,
                (true, false) => false,
                _ => continue,
            };
            let shown = if float {
                format!("/*{xmm}*/ {xmm}/*~ or {integer} */")
            } else {
                format!("{integer}/*~ or {xmm} */")
            };
            line.replace_range(at..at + 1, &shown);
            changed += 1;
        }
    }
    changed
}

/// The System V clause of a text whose calls list floating-point arguments
/// after the integer ones (`emit_text`).
const FLOATS_LISTED_LAST: &str =
    "floating-point arguments are listed after integer arguments; their positions are not known";

/// The clause of a text whose call of a function with no known prototype
/// may take integer arguments the function received.
const MAY_TAKE_INTEGERS: &str = "a call of a function with no known prototype may also take integer arguments this function received";

/// The readable guess that a System V call of floating-point arguments
/// takes no integer ones: `f(?, /*float*/ x)`, the `?` standing for
/// integer registers still holding what the function received, becomes
/// `f(/*~ no integer arguments */ /*float*/ x)`, in a function that itself
/// takes only floating-point parameters, and only at its first call,
/// before any loop. A callee reading an integer register there would read
/// what this function's caller left in it, which this function never
/// read. The known false case is a context pointer handed on untouched
/// next to the floating-point arguments (`ext_cb(ctx, x * 2)` with `ctx`
/// still in RDI), which the code cannot tell apart. Returns the number of
/// calls changed.
fn no_integer_arguments(lines: &mut [String]) -> usize {
    let Some(header) = lines
        .iter()
        .find_map(|line| line.strip_prefix("// assumes: "))
    else {
        return 0;
    };
    if !header.contains(FLOATS_LISTED_LAST) || !header.contains(MAY_TAKE_INTEGERS) {
        return 0;
    }
    let Some(at) = declaration(lines) else {
        return 0;
    };
    // Every parameter of the function's own is an XMM register.
    let declared = &lines[at];
    let (Some(open), Some(close)) = (declared.find('('), declared.rfind(')')) else {
        return 0;
    };
    let floats_only = declared[open + 1..close]
        .split(',')
        .map(str::trim)
        .filter(|param| !param.is_empty() && *param != "void")
        .all(|param| {
            param
                .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .and_then(|name| name.strip_prefix("xmm"))
                .is_some_and(|number| {
                    !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
                })
        });
    if !floats_only {
        return 0;
    }
    // Only the function's first call, before any loop or label: with no
    // call before it on any path, every integer argument register holds
    // its entry value or a value the function set, and one it set (on
    // any path) is listed (`calls::Held::Set`), so a leading `?` means
    // the function wrote none of them.
    for line in lines[at + 1..].iter_mut() {
        let text = line.trim_start();
        if ["while", "for (", "do", "} while", "goto ", "switch"]
            .iter()
            .any(|word| text.starts_with(word))
            || (text.ends_with(':') && !text.starts_with("//"))
        {
            return 0;
        }
        let ranges = code_ranges(line);
        let bytes = line.as_bytes();
        let Some(open) = (1..bytes.len()).find(|&at| {
            bytes[at] == b'(' && in_code(&ranges, at) && {
                let before = bytes[at - 1];
                before == b')' || (ident_byte(before) && !keyword_before(line, at))
            }
        }) else {
            continue;
        };
        if !line[open..].starts_with("(?, ") {
            return 0;
        }
        let Some(close) = closing(line, open, &ranges) else {
            return 0;
        };
        let shown = arguments(line, open, close, &ranges);
        if shown.len() < 2 || shown[1..].iter().any(|argument| !xmm_passed(argument)) {
            return 0;
        }
        line.replace_range(open + 1..open + 4, "/*~ no integer arguments */ ");
        return 1;
    }
    0
}

/// A call whose result is what the next line reads of XMM0's low lane, `f(x);
/// float v = _mm_cvtss_f32((__m128)__result_xmm0());`, as `float v = f(x)
/// /*~*/;`. The default text joins the two where the callee's code and
/// callers show it returns that scalar; what is left are calls through a
/// pointer, whose callee might return a vector. A call of a `sub_X` the
/// default text did not join stays.
fn float_results(lines: &mut Vec<String>) -> usize {
    let mut count = 0;
    let mut at = 0;
    while at + 1 < lines.len() {
        at += 1;
        let read = lines[at].trim_start();
        let Some((target, _)) = read
            .split_once(" = _mm_cvtss_f32((__m128)__result_xmm0());")
            .or_else(|| read.split_once(" = _mm_cvtsd_f64((__m128d)__result_xmm0());"))
            .filter(|(_, rest)| rest.trim().is_empty())
        else {
            continue;
        };
        let indent = lines[at].len() - read.len();
        let call = lines[at - 1].trim_start();
        // Another result of the call on the next line is read with it.
        let more = lines
            .get(at + 1)
            .is_some_and(|next| next.contains("__result_"));
        if more
            || lines[at - 1].len() - call.len() != indent
            || call.starts_with("sub_")
            || call.starts_with("__")
            || call.starts_with("return")
            || !call.ends_with(");")
            || call.ends_with("*/")
        {
            continue;
        }
        // One statement that is one call: no assignment outside its lists.
        let ranges = code_ranges(call);
        let bytes = call.as_bytes();
        let mut depth = 0i32;
        let mut plain = true;
        for (index, &byte) in bytes.iter().enumerate() {
            if !in_code(&ranges, index) {
                continue;
            }
            match byte {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth -= 1,
                b'=' | b'{' | b'}' | b'?' if depth == 0 => plain = false,
                b';' if index + 1 != bytes.len() => plain = false,
                _ => {}
            }
        }
        if !plain || depth != 0 {
            continue;
        }
        let joined = format!(
            "{}{target} = {} /*~*/;",
            &lines[at][..indent],
            &call[..call.len() - 1]
        );
        lines[at - 1] = joined;
        lines.remove(at);
        at -= 1;
        count += 1;
    }
    count
}

/// Whether the identifier that ends at `at` is a keyword (`if (`, `while
/// (`), not a called name.
fn keyword_before(line: &str, at: usize) -> bool {
    let start = line[..at]
        .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .map_or(0, |found| found + 1);
    matches!(
        &line[start..at],
        "if" | "while" | "for" | "switch" | "return" | "sizeof"
    )
}

/// The mark of a declaration that claims no return type (`return_type`).
pub(super) const UNCLAIMED: &str = "/*?*/ ";

/// `before`, the text in front of a value, without the mark of an argument
/// the callee may not take. The mark says how sure the argument is and
/// nothing of its value: what the text shows of it stays the same.
pub(crate) fn before_mark(before: &str) -> &str {
    before
        .trim_end()
        .strip_suffix(UNCLAIMED.trim_end())
        .unwrap_or(before)
}

/// The line of the function's declaration: the first line that starts a
/// definition (`T name(...) {`, also `struct T *name(...) {`, which no
/// definition of a structure looks like) at the left margin, perhaps claiming no
/// return type ([`UNCLAIMED`]) and noting the bits of a floating-point
/// result (`/*double*/ uint64_t`).
pub(crate) fn declaration(lines: &[String]) -> Option<usize> {
    lines.iter().position(|line| {
        let line = line.strip_prefix(UNCLAIMED).unwrap_or(line);
        let line = ["/*double*/ ", "/*float*/ "]
            .iter()
            .find_map(|note| line.strip_prefix(note))
            .unwrap_or(line);
        !line.starts_with([' ', '\t', '/', '}'])
            && !line.starts_with("typedef ")
            && !line.starts_with("extern ")
            && line.ends_with(") {")
            && line.contains('(')
    })
}

/// Leaves out the empty lines of the body: the read of a number the types
/// put on the line of the call before it.
fn drop_joined_reads(lines: &mut Vec<String>) {
    let Some(body) = declaration(lines) else {
        return;
    };
    // The declarations at its top are `tidy_declarations`' to order.
    let from = lines
        .iter()
        .rposition(|line| line.starts_with("    extern "))
        .map_or(body, |last| last.max(body));
    let mut at = 0;
    let mut code = false;
    lines.retain(|line| {
        at += 1;
        code |= at > from + 1 && !line.is_empty();
        !(code && line.is_empty())
    });
}

/// Puts each `extern` declaration on a line of its own where the types
/// applied put several on one, and leaves out the lines among them that
/// declare nothing any more.
fn tidy_declarations(lines: &mut Vec<String>) {
    let Some(at) = lines
        .iter()
        .position(|line| line.starts_with("    extern "))
    else {
        return;
    };
    let ours = |line: &String| line.is_empty() || line.starts_with("    extern ");
    let from = at
        - lines[..at]
            .iter()
            .rev()
            .take_while(|line| line.is_empty())
            .count();
    let count = lines[from..].iter().take_while(|line| ours(line)).count();
    let run = &lines[from..from + count];
    if !run
        .iter()
        .any(|line| line.is_empty() || line.contains("; extern "))
    {
        return;
    }
    let tidy: Vec<String> = run
        .iter()
        .filter(|line| !line.is_empty())
        .flat_map(|line| line.trim_start().trim_end_matches(';').split("; extern "))
        .map(|text| format!("    extern {};", text.trim_start_matches("extern ")))
        .collect();
    lines.splice(from..from + count, tidy);
}

/// Where the string or character literal that starts at `at` in `text` ends;
/// `None` where none does. What it holds is no code: a bracket, comma or
/// `/*` in it is no list's and no note's.
pub(crate) fn literal_end(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    match bytes.get(at)? {
        b'"' => {
            let mut end = at + 1;
            while end < bytes.len() && bytes[end] != b'"' {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            Some((end + 1).min(bytes.len()))
        }
        b'\'' => match (bytes.get(at + 1), bytes.get(at + 2), bytes.get(at + 3)) {
            (Some(b'\\'), Some(_), Some(b'\'')) => Some(at + 4),
            (Some(c), Some(b'\''), _) if *c != b'\\' && *c != b'\'' => Some(at + 3),
            _ => None,
        },
        _ => None,
    }
}

/// The byte ranges of `line` that are code: outside string and character
/// literals and comments. A `'` starts a character literal only where one
/// is spelled whole (`'a'`, `'\n'`); otherwise it is part of a name.
pub(crate) fn code_ranges(line: &str) -> Vec<Range<usize>> {
    let bytes = line.as_bytes();
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        let skip_to = match bytes[at] {
            b'"' | b'\'' => literal_end(line, at),
            b'/' if bytes.get(at + 1) == Some(&b'*') => Some(
                line[at + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |end| at + 2 + end + 2),
            ),
            b'/' if bytes.get(at + 1) == Some(&b'/') => Some(bytes.len()),
            _ => None,
        };
        match skip_to {
            Some(end) => {
                if start < at {
                    ranges.push(start..at);
                }
                start = end;
                at = end;
            }
            None => at += 1,
        }
    }
    if start < bytes.len() {
        ranges.push(start..bytes.len());
    }
    ranges
}

pub(crate) fn in_code(ranges: &[Range<usize>], at: usize) -> bool {
    ranges.iter().any(|range| range.contains(&at))
}

pub(super) fn ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The places where the identifier `name` starts in the code of `line`.
pub(super) fn identifier_places(line: &str, name: &str, ranges: &[Range<usize>]) -> Vec<usize> {
    line.match_indices(name)
        .map(|(at, _)| at)
        .filter(|&at| {
            in_code(ranges, at)
                && !line[..at].bytes().next_back().is_some_and(ident_byte)
                && !line[at + name.len()..]
                    .bytes()
                    .next()
                    .is_some_and(ident_byte)
        })
        .collect()
}

/// The index of the `)` that closes the `(` at `open`, skipping literals
/// and comments.
pub(super) fn closing(line: &str, open: usize, ranges: &[Range<usize>]) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in line.bytes().enumerate().skip(open) {
        if !in_code(ranges, at) {
            continue;
        }
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (byte == b')').then_some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The arguments between `open` and `close` (the call's parentheses),
/// split at top-level commas and trimmed.
pub(super) fn arguments<'l>(
    line: &'l str,
    open: usize,
    close: usize,
    ranges: &[Range<usize>],
) -> Vec<&'l str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = open + 1;
    for (at, byte) in line.bytes().enumerate().take(close).skip(open + 1) {
        if !in_code(ranges, at) {
            continue;
        }
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(line[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(line[start..close].trim());
    parts
}

/// Whether `text` has, outside brackets and literals, an operator that
/// binds no tighter than `!=` (so it needs parentheses as an operand).
fn loose_operator(text: &str) -> bool {
    let ranges = code_ranges(text);
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    for (at, &byte) in bytes.iter().enumerate() {
        if !in_code(&ranges, at) {
            continue;
        }
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'-' if bytes.get(at + 1) == Some(&b'>') => {}
            b'>' if at > 0 && bytes[at - 1] == b'-' => {}
            b'?' | b':' | b'=' | b'&' | b'|' | b'^' | b'<' | b'>' | b',' if depth == 0 => {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// The operand pairs (both orders) of every `isunordered(a, b)` in `lines`.
fn unordered_operands(lines: &[String]) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for line in lines {
        if !line.contains("isunordered(") {
            continue;
        }
        let ranges = code_ranges(line);
        for at in identifier_places(line, "isunordered", &ranges) {
            let open = at + "isunordered".len();
            if line.as_bytes().get(open) != Some(&b'(') {
                continue;
            }
            let Some(close) = closing(line, open, &ranges) else {
                continue;
            };
            if let [a, b] = arguments(line, open, close, &ranges)[..] {
                pairs.push((a.to_owned(), b.to_owned()));
                pairs.push((b.to_owned(), a.to_owned()));
            }
        }
    }
    pairs
}

/// Whether the expression starting at `start` and ending at `end` of
/// `line` may be replaced by an `==`/`!=` comparison without parentheses.
fn bare_comparison_fits(line: &str, start: usize, end: usize) -> bool {
    let before = line[..start].trim_end();
    let after = line[end..].trim_start();
    let before_fits = before.ends_with('(')
        || before.ends_with("&&")
        || before.ends_with("||")
        || before.ends_with('?')
        || (before.ends_with(':') && !before.ends_with("::"))
        || before.ends_with(',')
        || before.ends_with("return")
        || (before.ends_with('=')
            && !before.ends_with("==")
            && !before.ends_with("!=")
            && !before.ends_with("<=")
            && !before.ends_with(">="));
    let after_fits = after.starts_with(')')
        || after.starts_with(';')
        || after.starts_with(',')
        || after.starts_with("&&")
        || after.starts_with("||")
        || after.starts_with('?')
        || (after.starts_with(':') && !after.starts_with("::"));
    before_fits && after_fits
}

/// `line` with each `islessgreater(a, b)` printed `a != b /*~*/` and each
/// `!islessgreater(a, b)` printed `a == b /*~*/`, and how many changed;
/// `None` when none did. Operands `unordered` tests are left alone.
fn no_nan_compares(line: &str, unordered: &[(String, String)]) -> Option<(String, usize)> {
    const NAME: &str = "islessgreater";
    if !line.contains(NAME) {
        return None;
    }
    let ranges = code_ranges(line);
    let mut text = line.to_owned();
    let mut count = 0;
    // From the last, so earlier places keep their offsets.
    for at in identifier_places(line, NAME, &ranges).into_iter().rev() {
        let open = at + NAME.len();
        if line.as_bytes().get(open) != Some(&b'(') {
            continue;
        }
        let Some(close) = closing(line, open, &ranges) else {
            continue;
        };
        let [a, b] = arguments(line, open, close, &ranges)[..] else {
            continue;
        };
        if a.is_empty() || b.is_empty() || unordered.iter().any(|(x, y)| x == a && y == b) {
            continue;
        }
        let negated = at > 0
            && line.as_bytes()[at - 1] == b'!'
            && !(at > 1 && matches!(line.as_bytes()[at - 2], b'!' | b'='));
        let start = if negated { at - 1 } else { at };
        let operand = |side: &str| {
            if loose_operator(side) {
                format!("({side})")
            } else {
                side.to_owned()
            }
        };
        let operator = if negated { "==" } else { "!=" };
        let comparison = format!("{} {operator} {}", operand(a), operand(b));
        let replacement = if bare_comparison_fits(line, start, close + 1) {
            format!("{comparison} {MARKER}")
        } else {
            format!("({comparison}) {MARKER}")
        };
        text.replace_range(start..close + 1, &replacement);
        count += 1;
    }
    (count > 0).then_some((text, count))
}

/// Whether `text` is one operand of a cast: casts and prefix operators
/// before one postfix expression (a name, a literal or a group, then
/// calls, subscripts and members), with no operator of its own outside
/// brackets.
fn cast_operand(text: &str) -> bool {
    let ranges = code_ranges(text);
    let bytes = text.as_bytes();
    let mut at = 0;
    // Casts and prefix operators.
    loop {
        while bytes.get(at) == Some(&b' ') {
            at += 1;
        }
        match bytes.get(at) {
            Some(b'*' | b'-' | b'!' | b'~' | b'&') => at += 1,
            Some(b'(') => {
                let Some(close) = closing(text, at, &ranges) else {
                    return false;
                };
                let inside = &text[at + 1..close];
                let cast = !inside.is_empty()
                    && inside
                        .bytes()
                        .all(|byte| ident_byte(byte) || byte == b' ' || byte == b'*')
                    && !inside.bytes().all(|byte| byte.is_ascii_digit())
                    && close + 1 < text.len();
                if !cast {
                    break;
                }
                at = close + 1;
            }
            _ => break,
        }
    }
    let mut primary = false;
    while at < bytes.len() {
        if !in_code(&ranges, at) {
            // A comment after the operand (a literal's address).
            at += 1;
            continue;
        }
        match bytes[at] {
            b'(' | b'[' => {
                let Some(close) = (if bytes[at] == b'(' {
                    closing(text, at, &ranges)
                } else {
                    subscript_end(text, at, &ranges)
                }) else {
                    return false;
                };
                at = close + 1;
                primary = true;
            }
            b'.' if primary => at += 1,
            b'-' if primary && bytes.get(at + 1) == Some(&b'>') => at += 2,
            byte if ident_byte(byte) => {
                at += 1;
                primary = true;
            }
            b' ' if text[at..].trim().is_empty() || !in_code(&ranges, at + 1) => at += 1,
            _ => return false,
        }
    }
    primary
}

/// The index of the `]` that closes the `[` at `open`.
fn subscript_end(line: &str, open: usize, ranges: &[Range<usize>]) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in line.bytes().enumerate().skip(open) {
        if !in_code(ranges, at) {
            continue;
        }
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (byte == b']').then_some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// `line` with each call argument that is a conversion to `int` read as
/// its 32 bits zero-extended printed `(int32_t)x /*~*/`, and how many
/// changed; `None` when none did.
fn int_arguments(line: &str) -> Option<(String, usize)> {
    let mut text = line.to_owned();
    let mut count = 0;
    // One at a time, the last first, so that an argument inside another
    // is changed before the one around it is read again.
    while let Some((range, rest)) = int_argument(&text) {
        let replacement = format!("(int32_t){rest} {MARKER}");
        text.replace_range(range, &replacement);
        count += 1;
    }
    (count > 0).then_some((text, count))
}

/// Whether the `)` before `at` closes a cast `(T)`: a type name, perhaps
/// with `*` after it, not `(*p)` of a call through a pointer.
fn after_cast(line: &str, at: usize) -> bool {
    let bytes = line.as_bytes();
    let mut depth = 0usize;
    for open in (0..at).rev() {
        match bytes[open] {
            b')' => depth += 1,
            b'(' => {
                let Some(left) = depth.checked_sub(1) else {
                    return false;
                };
                depth = left;
                if depth == 0 {
                    let inside = line[open + 1..at - 1].trim();
                    return inside
                        .bytes()
                        .next()
                        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
                        && inside
                            .bytes()
                            .all(|byte| ident_byte(byte) || byte == b' ' || byte == b'*');
                }
            }
            _ => {}
        }
    }
    false
}

/// The last call argument of `line` that [`int_arguments`] changes: its
/// byte range and the operand of its conversion.
fn int_argument(line: &str) -> Option<(Range<usize>, String)> {
    const CONVERSION: &str = "(uint32_t)(int32_t)";
    const WIDE: &str = "(uint64_t)";
    if !line.contains(CONVERSION) {
        return None;
    }
    let ranges = code_ranges(line);
    let bytes = line.as_bytes();
    let mut last: Option<(Range<usize>, String)> = None;
    for at in 1..bytes.len() {
        // An argument list: a `(` after a name or a `)`.
        if bytes[at] != b'(' || !in_code(&ranges, at) {
            continue;
        }
        if !(ident_byte(bytes[at - 1]) || (bytes[at - 1] == b')' && !after_cast(line, at))) {
            continue;
        }
        let Some(close) = closing(line, at, &ranges) else {
            continue;
        };
        for argument in arguments(line, at, close, &ranges) {
            let from = argument.as_ptr() as usize - line.as_ptr() as usize;
            let rest = argument
                .strip_prefix(WIDE)
                .unwrap_or(argument)
                .strip_prefix(CONVERSION);
            if let Some(rest) = rest
                && cast_operand(rest)
                && last.as_ref().is_none_or(|(range, _)| range.start < from)
            {
                last = Some((from..from + argument.len(), rest.to_owned()));
            }
        }
    }
    last
}

/// What a `return` of the body gives back.
pub(super) enum Returned<'l> {
    Nothing,
    Constant,
    Value(&'l str),
}

/// The `return` statements of `line`: what each returns, and the byte
/// range of its expression.
pub(super) fn returns(line: &str) -> Vec<(Returned<'_>, Range<usize>)> {
    let ranges = code_ranges(line);
    let mut found = Vec::new();
    for at in identifier_places(line, "return", &ranges) {
        let from = at + "return".len();
        // The statement ends at the first `;` of code outside brackets.
        let mut depth = 0usize;
        let mut end = None;
        for (position, byte) in line.bytes().enumerate().skip(from) {
            if !in_code(&ranges, position) {
                continue;
            }
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b';' if depth == 0 => {
                    end = Some(position);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            continue;
        };
        let expression = line[from..end].trim();
        let returned = if expression.is_empty() {
            Returned::Nothing
        } else if constant(expression.strip_prefix(UNCLAIMED).unwrap_or(expression)) {
            Returned::Constant
        } else {
            Returned::Value(expression)
        };
        found.push((returned, from..end));
    }
    found
}

/// Whether `expression` is an integer literal, perhaps cast, negated or
/// in parentheses.
fn constant(expression: &str) -> bool {
    let mut text = expression.trim();
    loop {
        if let Some(inner) = text
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
            && closing(text, 0, &code_ranges(text)) == Some(text.len() - 1)
        {
            text = inner.trim();
            continue;
        }
        // A cast `(T)x`.
        if text.starts_with('(')
            && let Some(end) = text.find(')')
            && text[1..end]
                .bytes()
                .all(|byte| ident_byte(byte) || byte == b' ' || byte == b'*')
            && end + 1 < text.len()
        {
            text = text[end + 1..].trim();
            continue;
        }
        if let Some(rest) = text.strip_prefix('-') {
            text = rest.trim();
            continue;
        }
        break;
    }
    let digits = text.strip_prefix("0x").unwrap_or(text);
    !text.is_empty()
        && if text.starts_with("0x") {
            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
        } else {
            text.bytes().all(|byte| byte.is_ascii_digit())
        }
}

/// Whether `expression` may move into a comment: it calls nothing, writes
/// nothing and holds no comment.
pub(super) fn commentable(expression: &str) -> bool {
    let bytes = expression.as_bytes();
    let calls = bytes.iter().enumerate().any(|(at, &byte)| {
        byte == b'(' && at > 0 && (ident_byte(bytes[at - 1]) || bytes[at - 1] == b')')
    });
    !calls
        && !expression.contains("/*")
        && !expression.contains("*/")
        && !expression.contains("++")
        && !expression.contains("--")
        && !expression.contains('"')
        && !expression.contains('\'')
        && !expression.match_indices('=').any(|(at, _)| {
            let previous = bytes.get(at.wrapping_sub(1)).copied();
            let next = bytes.get(at + 1).copied();
            !matches!(previous, Some(b'=' | b'!' | b'<' | b'>')) && next != Some(b'=')
        })
}

/// The inferred-return-type guess on the whole function `lines`: 1 when
/// made.
fn inferred_return(lines: &mut Vec<String>) -> usize {
    let Some(at) = declaration(lines) else {
        return 0;
    };
    let Some(rest) = lines[at].strip_prefix(UNCLAIMED).map(str::to_owned) else {
        return 0;
    };
    let Some(ty) = return_type_line(&lines[..at])
        .and_then(|line| line.strip_prefix("inferred "))
        .and_then(|inferred| inferred.split(' ').next())
    else {
        return 0;
    };
    let ty = match ty {
        "void" => "void",
        "integer" => "uint64_t",
        "double" => "double",
        _ => return 0,
    };
    let Some(name) = declared_name(&rest) else {
        return 0;
    };
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return 0;
    };
    if ty == "void" {
        // The callers read no result: what the returns show goes.
        lines[at] = format!("void {MARKER} {}", &rest[name..]);
        if super::unread_text::drop_results(lines, at) {
            return 1;
        }
        lines[at] = format!("{UNCLAIMED}{rest}");
        return 0;
    }
    let mut body = lines[at + 1..at + 1 + end].to_vec();
    for line in &mut body {
        if !line.contains(UNCLAIMED) {
            continue;
        }
        let found = returns(line);
        let mut text = line.clone();
        for (returned, range) in found.into_iter().rev() {
            let Returned::Value(expression) = returned else {
                continue;
            };
            let Some(value) = expression.strip_prefix(UNCLAIMED) else {
                continue;
            };
            let replaced = if ty == "double" {
                // The double itself, not the bits the register holds.
                let value = value
                    .strip_prefix("/*double*/ __double_bits(")
                    .and_then(|bits| bits.strip_suffix(')'))
                    .unwrap_or(value);
                format!(" {value}")
            } else {
                format!(" {value}")
            };
            text.replace_range(range, &replaced);
        }
        *line = text;
    }
    lines[at] = format!("{ty} {MARKER} {}", &rest[name..]);
    lines[at + 1..at + 1 + end].clone_from_slice(&body);
    1
}

/// Where the name of the function a declaration line gives starts: after
/// its return type. Read from the left, as the name itself can hold spaces
/// (`Pool<Map<int,int> >::get`, `Grid::operator bool`,
/// `` `anonymous namespace'::run ``).
fn declared_name(line: &str) -> Option<usize> {
    let mut at = 0;
    // The words before the one that names the type, and its notes.
    loop {
        let rest = &line[at..];
        if rest.starts_with("/*") {
            at += rest.find("*/")? + 2;
        } else if rest.starts_with(' ') {
            at += 1;
        } else if let Some(word) = [
            "struct ",
            "class ",
            "union ",
            "enum ",
            "const ",
            "volatile ",
        ]
        .iter()
        .find(|word| rest.starts_with(**word))
        {
            at += word.len();
        } else {
            break;
        }
    }
    // The words of a basic type: `long` alone is one, `unsigned long long`
    // too, and what follows it otherwise is the name.
    const BASIC: [&str; 11] = [
        "unsigned", "signed", "long", "short", "int", "char", "double", "float", "__int64", "bool",
        "void",
    ];
    let basic = |at: usize| {
        let rest = &line[at..];
        let word = rest.split([' ', '*', '&']).next().unwrap_or_default();
        BASIC.contains(&word).then_some(at + word.len())
    };
    if let Some(mut end) = basic(at) {
        while line[end..].starts_with(' ')
            && let Some(next) = basic(end + 1)
        {
            end = next;
        }
        return after_type(line, end);
    }
    // One other word, with its template arguments.
    let mut depth = 0_usize;
    let mut end = None;
    for (offset, byte) in line[at..].bytes().enumerate() {
        match byte {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' | b')' | b']' => depth = depth.checked_sub(1)?,
            b' ' | b'*' if depth == 0 => {
                end = Some(at + offset);
                break;
            }
            _ => {}
        }
    }
    after_type(line, end?)
}

/// Where the name starts after the type that ends at `at`.
fn after_type(line: &str, mut at: usize) -> Option<usize> {
    loop {
        let rest = &line[at..];
        if rest.starts_with("/*") {
            at += rest.find("*/")? + 2;
        } else if rest.starts_with([' ', '*', '&']) {
            at += 1;
        } else if rest.starts_with("const ") {
            at += "const ".len();
        } else {
            break;
        }
    }
    (!line[at..].starts_with(['(', '{']) && at < line.len()).then_some(at)
}

/// `expression` without the `/* ... */` notes the text puts after its
/// operands (`&g /* 0x5328 */`).
pub(super) fn without_notes(expression: &str) -> String {
    let mut out = String::new();
    let mut rest = expression;
    while let Some(open) = rest.find("/*") {
        let Some(close) = rest[open + 2..].find("*/") else {
            break;
        };
        out.push_str(rest[..open].trim_end());
        rest = &rest[open + 2 + close + 2..];
    }
    out.push_str(rest);
    out
}

/// What the header `lines` before a declaration say of the return type.
/// The structs the text defines may stand between.
fn return_type_line(lines: &[String]) -> Option<&str> {
    lines
        .iter()
        .find_map(|line| line.strip_prefix("// return type: "))
}

/// The likely-void guess on the whole function `lines`: 1 when made.
fn likely_void(lines: &mut Vec<String>) -> usize {
    const TYPE: &str = "uint64_t ";
    let Some(at) = declaration(lines) else {
        return 0;
    };
    // A declaration that claims no return type (`/*?*/`) is guessed the
    // same way.
    let declared = lines[at].strip_prefix(UNCLAIMED).unwrap_or(&lines[at]);
    if !declared.starts_with(TYPE) {
        return 0;
    }
    let rest = declared[TYPE.len()..].to_owned();
    // RAX holds only what other work left (`left_over`).
    if return_type_line(&lines[..at]).is_some_and(|line| {
        line.starts_with("unknown (") && line.contains(super::left_over::EVIDENCE)
    }) {
        let kept = std::mem::replace(&mut lines[at], format!("void {MARKER} {rest}"));
        if super::unread_text::drop_results(lines, at) {
            return 1;
        }
        lines[at] = kept;
    }
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return 0;
    };
    let body = at + 1..at + 1 + end;
    let mut nothing = false;
    for line in &lines[body.clone()] {
        for (returned, _) in returns(line) {
            match returned {
                Returned::Nothing => nothing = true,
                Returned::Constant => return 0,
                Returned::Value(_) => {}
            }
        }
    }
    if !nothing {
        return 0;
    }
    lines[at] = format!("void {MARKER} {rest}");
    for line in &mut lines[body] {
        let found = returns(line);
        let mut text = line.clone();
        for (returned, range) in found.into_iter().rev() {
            if let Returned::Value(expression) = returned {
                let expression = expression.strip_prefix(UNCLAIMED).unwrap_or(expression);
                if commentable(expression) {
                    text.replace_range(range, &format!(" /*~ {expression} */"));
                }
            }
        }
        *line = text;
    }
    1
}

/// `expression` as RAX with only its low byte written,
/// `(upper & 0xffffffffffffff00) | low`: (upper, low).
pub(crate) fn byte_merge(expression: &str) -> Option<(&str, &str)> {
    if !expression.starts_with('(') {
        return None;
    }
    let close = closing(expression, 0, &code_ranges(expression))?;
    let upper = expression[1..close].strip_suffix(" & 0xffffffffffffff00")?;
    let low = expression[close + 1..].strip_prefix(" | ")?;
    (!upper.is_empty() && !low.is_empty()).then_some((upper, low))
}

/// The marker of a call whose arguments are inferred: the callee has no
/// known prototype (`emit_text`).
const INFERRED: &str = " /* arguments inferred */";

/// The readable guess that a call argument with only its low byte written,
/// `(upper & 0xffffffffffffff00) | low` (`mov r9b, 1`, `setcc dl`), is that
/// byte: `low /*~ low byte; upper bits of upper kept */`. Only at a call
/// whose arguments are inferred or not known (`?`): no prototype gives
/// the parameter's width, and only where `upper` has no effect of its own to drop. A
/// compiler writes only the low byte of a `bool` or `char` argument, and
/// both x86-64 conventions leave the bits above it undefined; the callee
/// may still see them, which the comment says. So is a variable given such a
/// value, `v5 = (unknown_rdx_X & 0xffffffffffffff00) | 1;`, whose upper bits
/// an earlier call left in an argument register: no source says what they
/// are. Returns the number of values changed.
fn byte_arguments(lines: &mut [String]) -> usize {
    let mut changed = bytes_over_unknown(lines);
    for line in lines.iter_mut().filter(|line| !line.starts_with("//")) {
        let ranges = code_ranges(line);
        let bytes = line.as_bytes();
        // The ranges of the arguments to change, with what replaces them.
        let mut places: Vec<(Range<usize>, String)> = Vec::new();
        for open in 1..bytes.len() {
            let before = bytes[open - 1];
            if bytes[open] != b'('
                || !in_code(&ranges, open)
                || !(before == b')' || ident_byte(before))
            {
                continue;
            }
            let Some(close) = closing(line, open, &ranges) else {
                continue;
            };
            // A call whose arguments are inferred, or not known (a `?`
            // among them): no prototype. `if (`, `while (` and the like are
            // neither.
            let shown = arguments(line, open, close, &ranges);
            if !line[close + 1..].starts_with(INFERRED) && !shown.contains(&"?") {
                continue;
            }
            for argument in shown {
                let Some((upper, low)) = byte_merge(argument) else {
                    continue;
                };
                if !commentable(upper) {
                    continue;
                }
                let at = argument.as_ptr() as usize - line.as_ptr() as usize;
                places.push((
                    at..at + argument.len(),
                    format!("{low} /*~ low byte; upper bits of {upper} kept */"),
                ));
            }
        }
        // Outermost first; a place inside one already taken is left.
        places.sort_by_key(|(range, _)| (range.start, std::cmp::Reverse(range.end)));
        let mut kept: Vec<(Range<usize>, String)> = Vec::new();
        for place in places {
            if kept
                .last()
                .is_none_or(|(last, _)| place.0.start >= last.end)
            {
                kept.push(place);
            }
        }
        for (range, text) in kept.into_iter().rev() {
            line.replace_range(range, &text);
            changed += 1;
        }
    }
    changed
}

/// The part of [`byte_arguments`] on variables. Only where the text reads
/// what the call left, `unknown_rdx_X`, for nothing but such values.
fn bytes_over_unknown(lines: &mut [String]) -> usize {
    const UPPER: &str = " = (unknown_r";
    let merged = |line: &str| -> Option<(String, String)> {
        let at = line.find(UPPER)? + " = ".len();
        let value = line[at..].strip_suffix(';')?;
        let (upper, low) = byte_merge(value)?;
        let register = upper.strip_prefix("unknown_")?.split('_').next()?;
        (upper.bytes().all(ident_byte)
            && ["rcx", "rdx", "rsi", "rdi", "r8", "r9"].contains(&register))
        .then(|| {
            (
                upper.to_owned(),
                format!(
                    "{}{low} /*~ low byte; upper bits of {upper} kept */;",
                    &line[..at]
                ),
            )
        })
    };
    let found: Vec<(usize, String, String)> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.starts_with("//") && line.contains(UPPER))
        .filter_map(|(at, line)| merged(line).map(|(upper, text)| (at, upper, text)))
        .collect();
    let mut changed = 0;
    for (at, upper, text) in &found {
        let alone = lines.iter().enumerate().all(|(index, line)| {
            line.starts_with("//")
                || identifier_places(line, upper, &code_ranges(line)).is_empty()
                || found
                    .iter()
                    .any(|(other, name, _)| other == &index && name == upper)
        });
        if alone {
            lines[*at] = text.clone();
            changed += 1;
        }
    }
    changed
}

/// The byte-result guess on the whole function `lines`: 1 when made.
fn byte_result(lines: &mut [String]) -> usize {
    let Some(at) = declaration(lines) else {
        return 0;
    };
    let declared = lines[at].strip_prefix(UNCLAIMED).unwrap_or(&lines[at]);
    // `uint64_t /*~*/`: the callers read RAX (`inferred_return`), which
    // says nothing of its width.
    let Some(rest) = declared
        .strip_prefix("uint64_t ")
        .map(|rest| rest.strip_prefix("/*~*/ ").unwrap_or(rest))
        .map(str::to_owned)
    else {
        return 0;
    };
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return 0;
    };
    let body = at + 1..at + 1 + end;
    let mut merges = 0;
    let mut edits: Vec<(usize, Range<usize>, String)> = Vec::new();
    for index in body.clone() {
        for (returned, range) in returns(&lines[index]) {
            let expression = lines[index][range.clone()].trim();
            let expression = expression.strip_prefix(UNCLAIMED).unwrap_or(expression);
            let replaced = match returned {
                Returned::Nothing => return 0,
                Returned::Constant => match literal(expression) {
                    Some((value, _)) if value < 0x100 => format!(" {expression}"),
                    _ => return 0,
                },
                Returned::Value(_) => {
                    if let Some((upper, low)) = byte_merge(expression) {
                        if !commentable(&without_notes(upper)) {
                            return 0;
                        }
                        merges += 1;
                        format!(" {low}")
                    } else if !expression.is_empty() && expression.bytes().all(ident_byte) {
                        match super::unread_text::held_as_byte(&lines[body.clone()], expression) {
                            Some(true) => {
                                merges += 1;
                                format!(" (uint8_t){expression}")
                            }
                            Some(false) => format!(" (uint8_t){expression}"),
                            None => return 0,
                        }
                    } else if expression.starts_with("(uint8_t)") || ends_in_call(expression) {
                        // A callee's result handed on: C converts it to the
                        // declared type.
                        format!(" {expression}")
                    } else {
                        return 0;
                    }
                }
            };
            edits.push((index, range, replaced));
        }
    }
    if merges == 0 {
        return 0;
    }
    for (index, range, replaced) in edits.into_iter().rev() {
        lines[index].replace_range(range, &replaced);
    }
    lines[at] = format!("uint8_t {MARKER} {rest}");
    1
}

/// Whether `expression` is one call, perhaps in parentheses.
fn ends_in_call(expression: &str) -> bool {
    let mut text = expression;
    while text.starts_with('(')
        && closing(text, 0, &code_ranges(text)) == Some(text.len() - 1)
        && text.len() > 2
    {
        text = &text[1..text.len() - 1];
    }
    super::unread_text::single_call(text)
}

/// The counted loops of the whole function `lines`: each
/// `v = K; while (true) { ...; if (v == C) break; v = v + 1; }` with
/// constants K <= C becomes `for (v = K; v < C + 1 /*~*/; v = v + 1) {
/// ... }`, the loop a compiler makes this one from (`T v = K;` declaring
/// `v` moves into the `for`). Both run the body for
/// K to C in turn; only the value `v` is left with differs, so `v` must be
/// named nowhere else but its declaration, never written in the body nor
/// have its address taken there, and C + 1 must fit its type. A `continue`
/// (which skips the step in one and not the other) or a label (a way in
/// past the test) in the loop leaves it as it is. How many changed.
fn counted_loops(lines: &mut Vec<String>) -> usize {
    let mut count = 0;
    let mut at = 1;
    while at < lines.len() {
        let Some(found) = counted_loop(lines, at) else {
            at += 1;
            continue;
        };
        let indent = &lines[at][..lines[at].len() - lines[at].trim_start().len()];
        let variable = &found.variable;
        let end = if found.hex {
            format!("{:#x}", found.last + 1)
        } else {
            (found.last + 1).to_string()
        };
        let header = format!(
            "{indent}for ({}{variable} = {}; {variable} < {end} {MARKER}; {variable} = {variable} + 1) {{",
            found.declared, found.first
        );
        lines.drain(found.close - 2..found.close);
        lines[at] = header;
        lines.remove(at - 1);
        count += 1;
    }
    count
}

/// A loop [`counted_loops`] rewrites.
struct CountedLoop {
    /// The line of the loop's closing brace.
    close: usize,
    variable: String,
    /// The initial value as the text spells it.
    first: String,
    /// The type and a space, when the initialiser declares the variable.
    declared: String,
    last: u64,
    /// Whether the test spells its constant in hex.
    hex: bool,
}

/// An unsigned integer constant as the printer writes it, and whether in
/// hex.
fn literal(text: &str) -> Option<(u64, bool)> {
    if let Some(hex) = text.strip_prefix("0x") {
        if hex.is_empty() || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        return Some((u64::from_str_radix(hex, 16).ok()?, true));
    }
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((text.parse().ok()?, false))
}

/// The largest value of the integer type a declaration line gives
/// `variable` (`uint32_t v1, v2;`, `int64_t v3 = 0;`), if the line declares
/// it.
fn declared_max(line: &str, variable: &str) -> Option<u64> {
    let (ty, rest) = line.trim_start().split_once(' ')?;
    let max = match ty {
        "uint8_t" => u64::from(u8::MAX),
        "int8_t" => i8::MAX as u64,
        "uint16_t" => u64::from(u16::MAX),
        "int16_t" => i16::MAX as u64,
        "uint32_t" => u64::from(u32::MAX),
        "int32_t" => i32::MAX as u64,
        "uint64_t" => u64::MAX,
        "int64_t" => i64::MAX as u64,
        _ => return None,
    };
    rest.strip_suffix(';')?
        .split(", ")
        .any(|item| {
            item == variable
                || item
                    .strip_prefix(variable)
                    .is_some_and(|after| after.starts_with(" = "))
        })
        .then_some(max)
}

/// Whether the code of `line` writes `variable` or takes its address.
fn written(line: &str, variable: &str, ranges: &[Range<usize>]) -> bool {
    identifier_places(line, variable, ranges)
        .into_iter()
        .any(|at| {
            let before = line[..at].trim_end();
            let after = line[at + variable.len()..].trim_start();
            (before.ends_with('&') && !before.ends_with("&&"))
                || before.ends_with("++")
                || before.ends_with("--")
                || after.starts_with("++")
                || after.starts_with("--")
                || (after.starts_with('=') && !after.starts_with("=="))
                || ["+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="]
                    .iter()
                    .any(|operator| after.starts_with(operator))
        })
}

/// Whether `line` is a label (not a `case` or `default` of a switch).
fn label(line: &str) -> bool {
    let text = line.trim();
    text.ends_with(':')
        && !text.starts_with("case ")
        && !text.starts_with("default")
        && text[..text.len() - 1].bytes().all(ident_byte)
}

/// The loop of [`counted_loops`] whose `while (true) {` is at `head`.
fn counted_loop(lines: &[String], head: usize) -> Option<CountedLoop> {
    let line = &lines[head];
    let indent = &line[..line.len() - line.trim_start().len()];
    if line.trim_start() != "while (true) {" {
        return None;
    }
    let close_text = format!("{indent}}}");
    let close = head
        + 1
        + lines[head + 1..]
            .iter()
            .position(|line| *line == close_text)?;
    if close < head + 3 {
        return None;
    }
    let inner = format!("{indent}    ");
    let test = lines[close - 2].strip_prefix(&inner)?;
    let step = lines[close - 1].strip_prefix(&inner)?;
    let (variable, last) = test
        .strip_prefix("if (")?
        .strip_suffix(") break;")?
        .split_once(" == ")?;
    if variable.is_empty()
        || variable.as_bytes()[0].is_ascii_digit()
        || !variable.bytes().all(ident_byte)
        || step != format!("{variable} = {variable} + 1;")
    {
        return None;
    }
    let (last, hex) = literal(last)?;
    // `v = K;`, or `T v = K;` declaring it.
    let init = lines[head - 1].strip_prefix(indent)?;
    let mut max = None;
    let (declared, assigned) = match init.split_once(' ') {
        Some((ty, rest)) if rest.starts_with(variable) && !ty.starts_with(variable) => {
            max = Some(declared_max(init, variable)?);
            (format!("{ty} "), rest)
        }
        _ => (String::new(), init),
    };
    let first = assigned
        .strip_prefix(variable)?
        .strip_prefix(" = ")?
        .strip_suffix(';')?;
    if literal(first)?.0 > last {
        return None;
    }
    for (position, text) in lines.iter().enumerate() {
        let ranges = code_ranges(text);
        let inside = position > head && position + 2 < close;
        if inside && (label(text) || !identifier_places(text, "continue", &ranges).is_empty()) {
            return None;
        }
        if identifier_places(text, variable, &ranges).is_empty()
            || position + 1 == head
            || position + 2 == close
            || position + 1 == close
        {
            continue;
        }
        if inside {
            if written(text, variable, &ranges) {
                return None;
            }
            continue;
        }
        // Outside the loop, only its declaration names it.
        max = Some(declared_max(text, variable)?);
    }
    if last >= max? {
        return None;
    }
    Some(CountedLoop {
        close,
        variable: variable.to_owned(),
        first: first.to_owned(),
        declared,
        last,
        hex,
    })
}
