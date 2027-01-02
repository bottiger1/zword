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
//!   hook or detour the function with. A value set for the return ahead of
//!   the check of the stack cookie (`mov eax, 1; ..; call
//!   __security_check_cookie`) is no leftover: such a function is declared
//!   `uint64_t /*~*/` where the callers' answer or a likely void would give
//!   `void`.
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
//!   0x100, a comparison, a byte it loads, a call's result or a value the
//!   function holds or reads as a byte, is declared `uint8_t /*~*/`. Each
//!   such return gives the byte, `return 1;`, and a value read as a byte
//!   its low byte, `return (uint8_t)v1;`.
//! - pointer result: a function declared `uint64_t` of which every return
//!   gives a variable or parameter declared a pointer, the address of a
//!   member of what one points to, or 0, is declared `void * /*~*/`; its
//!   returns lose their `(uint64_t)`. Not a pointer to a type: a caller's
//!   `sub_X(a) + 8` counts bytes.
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
//! - float parameter: `float xmm1 /*~*/`, in the default text too: the
//!   function, or one it hands the parameter to, computes with the low 32 bits
//!   of the register or stores them with MOVSS, and no direct call shows that a
//!   `float` is there. The low half of a `double` is read in the same way. No
//!   mark where each direct call leaves a `float`, or where the parameter goes
//!   to one a library function declares `float`.
//!
//! - vtable by its form: the class layer names a table without a `_ZTV`
//!   symbol, `&Dog::vftable`, when it has the form {offset, typeinfo of the
//!   class, code...}. The `// assumes:` line says so and lists the tables;
//!   the names themselves carry no mark.
//!
//! Other layers make guesses of their own in this mode (the class layer
//! types parameters and `this`, and names a virtual call by its object's
//! static type's slot function); they hand their counts to [`apply`].

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use serde_json::{Value, json};

use super::line_trace::{LineTrace, Step};
use super::unread_text::{own_values, with_marks};
use crate::types::register_locals::{Named, Names};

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

/// What the readable view's type layer writes behind a line that reads a
/// `float` or `double` out of XMM0 after a call that is stated to return
/// something else: [`float_results`] leaves the two apart. No text is shown
/// with this.
pub(crate) const OTHER_RESULT: &str = " // of another type";

/// The field that says a function has a signature the text does not follow.
pub const SIGNATURE_NOT_APPLIED: &str = "signature_not_applied";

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
    /// A callee named after a base that classes may have it from, or whose
    /// overrides may only have the same code (`classes::Naming::Base`). The
    /// default text has this mark too.
    InheritedName,
    /// The function's frame as one structure local, its objects members
    /// (`stack_objects`).
    StackFrame,
    /// A callee named by the one library function its code resembles.
    LibraryName,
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
    /// `void *` for a function each of whose returns gives a pointer.
    PointerResult,
    /// A `float` parameter whose function reads only the low 32 bits of its
    /// register, where no call shows a `float` there. The default text has this
    /// mark too.
    FloatParameter,
}

impl Candidate {
    const ALL: [Self; 24] = [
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
        Self::InheritedName,
        Self::StackFrame,
        Self::LibraryName,
        Self::LeftoverArgument,
        Self::NoIntegerArguments,
        Self::PositionRegister,
        Self::ByteArgument,
        Self::InferredThis,
        Self::FloatResult,
        Self::PrototypeArguments,
        Self::CalledParameter,
        Self::PointerResult,
        Self::FloatParameter,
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
            Self::InheritedName => "inherited_name",
            Self::StackFrame => "stack_frame",
            Self::LibraryName => "library_name",
            Self::LeftoverArgument => "leftover_argument",
            Self::NoIntegerArguments => "no_integer_arguments",
            Self::PositionRegister => "position_register",
            Self::ByteArgument => "byte_argument",
            Self::InferredThis => "inferred_this",
            Self::FloatResult => "float_result",
            Self::PrototypeArguments => "prototype_arguments",
            Self::CalledParameter => "called_parameter",
            Self::PointerResult => "pointer_result",
            Self::FloatParameter => "float_parameter",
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
            Self::InheritedName => "name after an inferred base or one of several classes",
            Self::StackFrame => "stack frame",
            Self::LibraryName => "library name",
            Self::LeftoverArgument => "left over argument",
            Self::NoIntegerArguments => "no integer arguments",
            Self::PositionRegister => "integer register of a position",
            Self::ByteArgument => "byte argument",
            Self::InferredThis => "inferred this class",
            Self::FloatResult => "float result",
            Self::PrototypeArguments => "arguments past a prototype",
            Self::CalledParameter => "called parameter",
            Self::PointerResult => "pointer result",
            Self::FloatParameter => "float parameter",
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
    /// What the text calls the `bool`s of the loaded types
    /// ([`Self::with_references`]).
    bools: super::truth::Bools,
    /// What the callees of the text return ([`Self::with_references`]).
    results: super::call_values::Results,
    /// The callees that are functions, and no pointers to some
    /// ([`Self::with_functions`]).
    functions: BTreeSet<String>,
    /// The variables the loaded types name ([`Self::with_locals`]).
    locals: Vec<Named>,
    /// The loaded types have a signature of the function, or its decorated
    /// name, which says what it returns ([`Self::with_references`]).
    signed: bool,
    /// Marks in lines the view shows more than once
    /// ([`super::tail_copies`]). Only the count line says it.
    written_again: usize,
    /// Marks in copies that went into one ([`super::equal_ends`]).
    joined: usize,
    /// How often those copies gave each variable a value.
    joined_writes: BTreeMap<String, usize>,
    /// The structures the text no longer defines, each with the one that
    /// stands for it ([`super::shared_structs`]).
    shared: HashMap<String, String>,
    /// The loaded types the text shows ([`Self::with_references`]).
    used_types: Vec<String>,
    /// Which calls are alike for an exception ([`Self::with_calls`]).
    calls: super::call_pads::Calls,
}

impl Guesses {
    pub fn add(&mut self, candidate: Candidate, count: usize) {
        if count > 0 {
            *self.counts.entry(candidate).or_default() += count;
        }
    }

    /// With the names [`rename`](crate::types::register_locals::rename) is
    /// going to give variables of the text.
    pub(crate) fn with_locals(mut self, names: &Names) -> Self {
        self.locals.clone_from(&names.named);
        self
    }

    /// How many assignments of each variable went into another: an equal one,
    /// or one line with it that chooses the value.
    pub(crate) fn joined_writes(&self) -> &BTreeMap<String, usize> {
        &self.joined_writes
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

    /// With what the function's exception tables say of the calls in the
    /// text ([`super::call_pads::calls`]).
    pub(crate) fn with_calls(mut self, calls: super::call_pads::Calls) -> Self {
        self.calls = calls;
        self
    }

    /// With what the text calls functions of the image and imports
    /// ([`super::call_pads::functions`]).
    pub(crate) fn with_functions(mut self, functions: BTreeSet<String>) -> Self {
        self.functions = functions;
        self
    }

    /// These with what the loaded types say of the text, in a decompile
    /// answer's `types`: the parameters that are `references`, the `bools`, and
    /// the `results` of its callees.
    #[must_use]
    pub fn with_references(mut self, types: &Value) -> Self {
        self.references = references(types);
        self.bools = super::truth::Bools::from_json(&types[super::truth::BOOLS]);
        self.results = super::call_values::Results::from_json(&types[super::call_values::RESULTS]);
        self.signed = types["signature"].is_object() || types[SIGNATURE_NOT_APPLIED] == true;
        self.used_types = (types["types_used"].as_array().into_iter().flatten())
            .filter_map(|used| Some(used["name"].as_str()?.to_owned()))
            .collect();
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
        let again = self.written_again;
        let gone = self.joined;
        let (total, again) = match again.cmp(&gone) {
            Ordering::Equal => (total, String::new()),
            Ordering::Greater => {
                let more = again - gone;
                (total + more, format!(", in copied lines {more}"))
            }
            Ordering::Less => {
                let less = gone - again;
                let left = total.saturating_sub(less);
                (left, format!(", less {less} in copies joined"))
            }
        };
        Some(format!(
            "// guesses: {total} marked {MARKER} ({})",
            parts.join(", ") + &again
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
    let trace = None;
    apply_traced(lines, whole, prior, stack, convention, private_slots, trace)
}

/// [`apply_framed_with`], noting in `trace` where the lines go.
pub(crate) fn apply_traced(
    lines: &mut Vec<String>,
    whole: bool,
    prior: &Guesses,
    stack: Option<&super::stack_floor::StackFacts>,
    convention: Option<crate::ir::CallConvention>,
    private_slots: &[i64],
    mut trace: Option<&mut LineTrace>,
) -> Guesses {
    let plain = super::maybe_more::without(lines);
    let mut other = (plain.as_ref()).and(trace.as_deref().cloned());
    let step = trace.as_deref_mut();
    let guesses = rewrite(lines, whole, prior, stack, convention, private_slots, step);
    // The note of the arguments a call may have on the stack is read as part
    // of a line, and makes it longer. The text is what it is without one.
    if let Some(mut plain) = plain {
        if let Some(other) = &mut other {
            other.step(&plain, Step::Rewrite);
        }
        let step = other.as_mut();
        let others = rewrite(
            &mut plain,
            whole,
            prior,
            stack,
            convention,
            private_slots,
            step,
        );
        if guesses != others || !super::maybe_more::same_text(lines, &plain) {
            *lines = plain;
            if let Some((trace, other)) = trace.zip(other) {
                *trace = other;
            }
            return others;
        }
    }
    guesses
}

/// [`apply_framed_with`] of the lines as they are.
fn rewrite(
    lines: &mut Vec<String>,
    whole: bool,
    prior: &Guesses,
    stack: Option<&super::stack_floor::StackFacts>,
    convention: Option<crate::ir::CallConvention>,
    private_slots: &[i64],
    mut trace: Option<&mut LineTrace>,
) -> Guesses {
    // After each pass, so that its change is seen on its own.
    let mut seen = |lines: &[String], step: Step| {
        if let Some(trace) = trace.as_deref_mut() {
            trace.step(lines, step);
        }
    };
    let mut guesses = prior.clone();
    let floats = unmark_floats(lines);
    let written = match whole {
        true => write_references(lines, &prior.references),
        false => Vec::new(),
    };
    // No line of the function: a member read where its copy was used.
    lines.retain(|line| line.trim_start() != crate::types::present::READ_IN_PLACE);
    seen(lines, Step::Rewrite);
    if !whole {
        drop_other_result(lines);
    }
    // The members of the frame that are variables of their own, and the guesses
    // the structure is.
    let mut variables = (Vec::new(), 0);
    // What is known of a stack that got no structure.
    let mut typed_stack = None;
    if whole {
        crate::types::present::wide::own_lines(lines);
        seen(lines, Step::Split);
        split_results(lines);
        seen(lines, Step::Split);
        tidy_declarations(lines);
        seen(lines, Step::Split);
        own_types(lines);
        seen(lines, Step::Rewrite);
        super::low_lane::numbers(lines);
        seen(lines, Step::Rewrite);
        let sets_result = stack.is_some_and(|stack| stack.sets_result);
        // The stack's arrays read what a loop counts.
        guesses.add(Candidate::CountedLoop, counted_loops(lines));
        seen(lines, Step::Rewrite);
        guesses.add(
            Candidate::InferredReturn,
            inferred_return(lines, sets_result),
        );
        seen(lines, Step::Rewrite);
        if !sets_result {
            guesses.add(Candidate::LikelyVoid, with_marks(lines, likely_void));
        }
        seen(lines, Step::Rewrite);
        guesses.add(
            Candidate::ByteResult,
            with_marks(lines, |lines| byte_result(lines)),
        );
        seen(lines, Step::Rewrite);
        // `mov rax, rsp` of a prologue, once no return shows what is left of
        // it.
        if stack.is_some() && lines.iter().any(|line| line.ends_with(" = rsp;")) {
            super::unread_text::drop_unread_values(lines);
        }
        seen(lines, Step::Rewrite);
        if let Some(at) = declaration(lines) {
            super::stack_objects::join_buffers(lines, at);
        }
        seen(lines, Step::Rewrite);
        let mut frame = false;
        if let Some(mut stack) = stack.cloned() {
            let typed;
            (stack.typed, typed) = super::stack_types::retype_locals(lines, &stack.typed);
            if let Some(at) = declaration(lines) {
                let made = super::stack_arrays::apply(lines, at, &stack, private_slots);
                frame = made.frame;
                guesses.add(Candidate::StackFrame, typed);
                variables = (made.variables, made.guessed);
            }
            typed_stack = (!frame && variables.1 == 0).then_some(stack);
        }
        seen(lines, Step::Rewrite);
        let unordered = unordered_operands(lines);
        let mut compares = 0;
        for line in lines.iter_mut() {
            if let Some((text, count)) = no_nan_compares(line, &unordered) {
                *line = text;
                compares += count;
            }
        }
        guesses.add(Candidate::NoNanCompare, compares);
        seen(lines, Step::Rewrite);
        let mut arguments = 0;
        for line in lines.iter_mut() {
            if let Some((text, count)) = int_arguments(line) {
                *line = text;
                arguments += count;
            }
        }
        guesses.add(Candidate::IntArgument, arguments);
        seen(lines, Step::Rewrite);
        guesses.add(
            Candidate::LeftoverArgument,
            with_marks(lines, |lines| leftover_arguments(lines, convention)),
        );
        guesses.add(
            Candidate::LeftoverArgument,
            compared_targets(lines, convention),
        );
        guesses.add(
            Candidate::LibraryName,
            with_marks(lines, |lines| library_names(lines)),
        );
        seen(lines, Step::Rewrite);
        guesses.add(
            Candidate::ByteArgument,
            with_marks(lines, |lines| byte_arguments(lines)),
        );
        seen(lines, Step::Rewrite);
        guesses.add(Candidate::FloatResult, float_results(lines));
        seen(lines, Step::Rewrite);
        drop_other_result(lines);
        let (count, callees) = past_prototypes(lines);
        guesses.add(Candidate::PrototypeArguments, count);
        guesses.bounded_callees = callees;
        seen(lines, Step::Rewrite);
        super::unread_text::drop_unread_values(lines);
        seen(lines, Step::Rewrite);
        if super::known_flags::apply(lines) {
            super::unread_text::drop_unread_values(lines);
        }
        seen(lines, Step::Rewrite);
        super::unread_text::drop_last_return(lines);
        seen(lines, Step::Fall);
        super::switch_text::as_written(lines);
        seen(lines, Step::Rewrite);
        // The header says it.
        lines.retain(|line| line != crate::types::present::STATED_VOID);
        drop_joined_reads(lines);
        seen(lines, Step::Rewrite);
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
        seen(lines, Step::Rewrite);
        super::copies::apply(lines, &prior.locals);
        seen(lines, Step::Rewrite);
        for line in lines.iter_mut() {
            super::plain_numbers::drop_addresses(line);
        }
        super::set_once::apply(lines);
        seen(lines, Step::Rewrite);
        super::fold_loads::apply(
            lines,
            stack.is_some_and(|stack| stack.entered_by_call),
            frame,
            stack.is_none_or(|stack| stack.guarded),
        );
        seen(lines, Step::Rewrite);
        join_unnamed(lines);
        seen(lines, Step::Rewrite);
        super::tail_copies::drop_jumps_to_next(lines);
        seen(lines, Step::Fall);
        let marks = |lines: &[String]| -> usize {
            lines.iter().map(|line| line.matches(MARKER).count()).sum()
        };
        let before = marks(lines);
        super::tail_copies::apply(lines);
        seen(lines, Step::Fall);
        guesses.written_again = marks(lines).saturating_sub(before);
        super::known_flags::apply(lines);
        seen(lines, Step::Rewrite);
        super::flag_values::apply(lines);
        seen(lines, Step::Rewrite);
        // A value written out where it was read (`set_once`, `fold_loads`) has
        // no reader any more.
        super::unread_text::drop_unread_values(lines);
        seen(lines, Step::Rewrite);
        super::value_groups::split(lines, &prior.bools);
        seen(lines, Step::Rewrite);
        super::truth::apply(lines, &prior.bools);
        seen(lines, Step::Rewrite);
        super::value_groups::settle(lines);
        seen(lines, Step::Rewrite);
        super::loop_blocks::apply(lines);
        seen(lines, Step::Rewrite);
        super::comment_only::apply(lines);
        seen(lines, Step::Rewrite);
        let before = marks(lines);
        guesses.joined_writes = super::equal_ends::apply(lines, &prior.bools, &prior.calls);
        seen(lines, Step::Join);
        guesses.joined = before.saturating_sub(marks(lines));
        let before = marks(lines);
        super::forward_jumps::apply(lines, &prior.bools);
        seen(lines, Step::Fall);
        guesses.written_again += marks(lines).saturating_sub(before);
        super::switch_text::bare_selectors(lines);
        seen(lines, Step::Rewrite);
        if !prior.signed {
            guesses.add(Candidate::PointerResult, pointer_result(lines));
        }
    }
    for line in lines.iter_mut() {
        super::plain_numbers::drop_addresses(line);
        declare_without_value(line);
    }
    if whole {
        super::case_values::apply(lines);
        seen(lines, Step::Rewrite);
    }
    for name in written {
        if let Some(at) = declaration(lines)
            && let Some(place) = parameter_place(&lines[at], &name)
            && lines[at][..place].ends_with('&')
        {
            lines[at].remove(place - 1);
        }
    }
    seen(lines, Step::Rewrite);
    let (variables, guessed) = variables;
    if variables.is_empty() || !super::stack_objects::name_variables(lines, &variables) {
        guesses.add(Candidate::StackFrame, guessed);
    }
    if let Some(stack) = typed_stack
        && let Some(at) = declaration(lines)
    {
        guesses.add(
            Candidate::StackFrame,
            super::stack_objects::with_landing_pads(lines, at, &stack, private_slots),
        );
        seen(lines, Step::Rewrite);
    }
    if let Some(at) = declaration(lines) {
        let marked = float_marks(&lines[at], &floats).len();
        guesses.add(Candidate::FloatParameter, marked);
    }
    if let Some(line) = guesses.count_line() {
        let at = declaration(lines).unwrap_or(0);
        lines.insert(at, line);
    }
    assume(lines, VTABLES_BY_FORM, &guesses.assumed_vtables);
    assume(lines, PAST_PROTOTYPE, &guesses.bounded_callees);
    // Every pass above reads `x = x + 1`.
    if whole {
        super::signed_halves::apply(lines);
        seen(lines, Step::Rewrite);
        super::signed_halves::complements(lines);
        seen(lines, Step::Rewrite);
        if let Some(header) = super::truth::header(lines) {
            crate::types::signs::complements(lines, header);
        }
        super::chosen::apply(lines, &mut guesses.joined_writes);
        seen(lines, Step::Choose);
        super::chosen::hand_on(lines, |name| {
            prior.locals.iter().any(|local| local.was == name)
        });
        seen(lines, Step::Rewrite);
        let named = |name: &str| prior.locals.iter().any(|local| local.was == name);
        let known = super::call_values::Known {
            results: &prior.results,
            bools: &prior.bools,
            functions: &prior.functions,
        };
        while super::call_values::round(lines, known, named) {
            seen(lines, Step::Rewrite);
        }
        super::compound::apply(lines);
        seen(lines, Step::Rewrite);
        guesses.shared = super::shared_structs::apply(lines, &prior.used_types);
        super::quiet::mark_empty_arms(lines);
        seen(lines, Step::Rewrite);
        // The passes above read `T v = x;`.
        super::crossed::apply(lines);
        seen(lines, Step::Rewrite);
        if let Some(part) = stack.and_then(|stack| stack.part.as_deref()) {
            declare_part(lines, part);
        }
    }
    if let Some(at) = declaration(lines) {
        for end in float_marks(&lines[at], &floats).into_iter().rev() {
            lines[at].insert_str(end, &format!(" {MARKER}"));
        }
    }
    seen(lines, Step::Rewrite);
    guesses
}

/// `uint64_t v3 = f() /* gives nothing */;`, of a `void` f, as
/// `uint64_t v3; f();`, and any other line without the mark
/// ([`crate::types::present::GIVES_NOTHING`]).
pub(super) fn declare_without_value(line: &mut String) {
    let mark = format!(" {}", crate::types::present::GIVES_NOTHING);
    let Some(at) = line.find(&mark) else {
        return;
    };
    line.replace_range(at..at + mark.len(), "");
    if let Some(equals) = line.find(" = ")
        && let [_, .., name] = line[..equals].split_whitespace().collect::<Vec<_>>()[..]
        && name.trim_start_matches('*').starts_with('v')
        && !line.trim_start().starts_with("if ")
    {
        line.replace_range(equals..equals + 3, "; ");
    }
}

/// Writes before the declaration what `part` of another function this one is
/// the code of ([`StackFacts::part`]), and leaves out what the source has no
/// name for: the parameters, where the body reads none of them, and the type
/// of a block that is never left.
///
/// [`StackFacts::part`]: super::stack_floor::StackFacts::part
pub(crate) fn declare_part(lines: &mut Vec<String>, part: &str) {
    const NEVER: &str = "// return type: unknown (never returns)";
    let Some(at) = declaration(lines) else {
        return;
    };
    let Some(open) = lines[at].rfind('(') else {
        return;
    };
    let parameters = lines[at][open + 1..].trim_end_matches(") {").to_owned();
    let read = |name: &str| {
        lines[at + 1..]
            .iter()
            .any(|line| super::unread_text::mentions(line, name))
    };
    let names: Vec<&str> = parameters
        .split(", ")
        .filter_map(|parameter| parameter.rsplit([' ', '*']).next())
        .collect();
    let registers = |name: &&str| ["rcx", "rdx", "r8", "r9"].contains(name);
    let frame = match read("rdx") {
        true => ", whose frame is rdx",
        false => "",
    };
    if names.iter().all(registers) && !names.iter().any(|name| read(name)) {
        lines[at].replace_range(open.., "() {");
    }
    if let Some(line) = lines[..at].iter().position(|line| line == NEVER)
        && let Some(claimed) = lines[at].strip_prefix(UNCLAIMED)
    {
        lines[at] = claimed.to_owned();
        lines[line] = "// never returns".to_owned();
    }
    lines.insert(at, format!("// {part}{frame}"));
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
    say(lines, &format!("{clause}: {}", names.join(", ")));
}

/// Add `clause` to the `// assumes:` line, as [`assume`] does.
pub(super) fn say(lines: &mut Vec<String>, clause: &str) {
    let declared = declaration(lines);
    let head = declared.unwrap_or(lines.len());
    if let Some(line) = lines[..head]
        .iter_mut()
        .find(|line| line.starts_with("// assumes: "))
    {
        line.push_str("; ");
        line.push_str(clause);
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
    apply_answer_framed(
        answer,
        None,
        None,
        &[],
        &Names::default(),
        Default::default(),
        BTreeSet::new(),
    );
}

/// Whether a decompile answer holds the whole text of its function.
pub fn is_whole(answer: &Value) -> bool {
    answer["offset"].as_u64().unwrap_or(0) == 0
        && answer.get("next_offset").is_none_or(Value::is_null)
        && answer["complete_text"] != false
}

/// [`apply_answer`] given what the graph says about the stack and what else
/// [`apply_framed_with`] takes, the names of its variables, and which of its
/// calls are alike for an exception. Gives [`Guesses::joined_writes`].
pub(crate) fn apply_answer_framed(
    answer: &mut Value,
    stack: Option<&super::stack_floor::StackFacts>,
    convention: Option<crate::ir::CallConvention>,
    private_slots: &[i64],
    names: &Names,
    calls: super::call_pads::Calls,
    functions: BTreeSet<String>,
) -> BTreeMap<String, usize> {
    let Some(text) = answer["pseudocode"].as_str() else {
        return BTreeMap::new();
    };
    let whole = is_whole(answer);
    let prior = Guesses::from_json(&answer["classes"]["readable"])
        .with_references(&answer["types"])
        .with_locals(names)
        .with_calls(calls)
        .with_functions(functions);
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
    if !guesses.shared.is_empty()
        && let Some(types) = answer
            .get_mut("decompilation")
            .and_then(|decompilation| decompilation.get_mut("library_types"))
    {
        super::shared_structs::rename_in(types, &guesses.shared);
    }
    // Said to the passes over the text alone.
    if let Some(types) = answer.get_mut("types").and_then(Value::as_object_mut) {
        types.remove(super::truth::BOOLS);
        types.remove(super::call_values::RESULTS);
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
    guesses.joined_writes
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
/// past them, or one that cannot move into a comment: a call, or a read of
/// memory, which a comment does not make. Nor where one past them is a value
/// an XMM register passes (`/*double*/ v1`): System V lists those after the
/// integer ones, so a spurious integer argument would push a real one past
/// the count.
fn trimmed_call(line: &str, open: usize, parameters: usize, own: &[String]) -> Option<String> {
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
    let reading = reading_arguments(&past, own);
    let named = |argument: &String| super::unread_text::undeclared(argument, own);
    if !reading.is_empty() && !past.iter().any(named) {
        return None;
    }
    let mut kept: Vec<&str> = shown[..parameters].to_vec();
    kept.extend(reading.iter().map(String::as_str));
    let kept = kept.join(", ");
    let space = if kept.is_empty() { "" } else { " " };
    let moved = match past[reading.len()..].join(", ") {
        moved if moved.is_empty() => moved,
        moved => format!("{space}/*~ {moved} */"),
    };
    Some(format!("{}({kept}{moved}{}", &line[..open], &line[close..]))
}

/// Those of the arguments `past`, which a callee does not take, that stay for
/// the memory they read, and the ones before them. Of one that names a
/// register the text does not declare the read alone stays. None where the
/// text would still name one: then all go into a comment.
fn reading_arguments(past: &[String], own: &[String]) -> Vec<String> {
    let mut kept = Vec::new();
    for argument in past {
        match super::unread_text::separate_reads(argument, own).as_deref() {
            Some([read]) => kept.push((true, read.clone())),
            Some([]) => kept.push((false, argument.trim().to_owned())),
            _ => return Vec::new(),
        }
    }
    let count = kept.iter().rposition(|(reads, _)| *reads);
    kept.truncate(count.map_or(0, |last| last + 1));
    let kept: Vec<String> = kept.into_iter().map(|(_, text)| text).collect();
    match (kept.iter()).any(|argument| super::unread_text::undeclared(argument, own)) {
        true => Vec::new(),
        false => kept,
    }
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
    let own = own_values(lines);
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
                    && let Some(text) =
                        trimmed_call(line, at + shown.len(), prototype.parameters, &own)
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
/// documentation). An argument that is itself a call or reads memory stays,
/// and so does everything before it. Returns the number of calls changed.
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
    let own = own_values(lines);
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
            let mut shown = arguments(line, open, close, &ranges);
            // `? /* stack argument not shown */` stays behind the note.
            let open_end = shown
                .last()
                .filter(|last| {
                    let last = last.trim();
                    last.starts_with("? /* ") && last.ends_with(" not shown */")
                })
                .map(|last| last.trim().to_owned());
            if open_end.is_some() {
                shown.pop();
            }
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
            let first = shown.len() - unread;
            let past: Vec<String> = shown[first..]
                .iter()
                .map(|argument| without_notes(argument))
                .collect();
            let reading = reading_arguments(&past, &own);
            let unread = unread - reading.len();
            let (count, reason) = if unread >= base {
                (unread, "not read by the callee")
            } else {
                (base, "left over")
            };
            let kept = shown.len() - count;
            // What a kept argument reads, without the rest of it.
            let alone: Vec<(usize, String)> = (first..kept)
                .zip(reading)
                .filter(|(index, read)| without_notes(shown[*index]).trim() != read)
                .collect();
            if count == 0 && alone.is_empty() {
                continue;
            }
            let moved: Vec<String> = shown
                .iter()
                .enumerate()
                .skip(kept)
                .map(|(index, argument)| {
                    format!("{} {}", registers[index], without_notes(argument).trim())
                })
                .collect();
            let mut list: Vec<&str> = shown[..kept].to_vec();
            for (index, read) in &alone {
                list[*index] = read;
            }
            let list = list.join(", ");
            let space = if list.is_empty() { "" } else { " " };
            let moved = match moved.join(", ") {
                moved if moved.is_empty() => moved,
                moved => format!("{space}/*~ {reason}: {moved} */"),
            };
            let text = format!(
                "{}({list}{moved}{}{}",
                &line[..open],
                open_end.map_or(String::new(), |end| format!(", {end}")),
                &line[close..]
            );
            *line = text;
            changed += 1;
        }
    }
    changed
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
/// stand for further arguments and is left as it is. Returns the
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
/// default text did not join stays, and so does one before a line with
/// [`OTHER_RESULT`], and one of a C library function that is declared to
/// return the other type.
fn float_results(lines: &mut Vec<String>) -> usize {
    let mut count = 0;
    let mut at = 0;
    while at + 1 < lines.len() {
        at += 1;
        let read = lines[at].trim_start();
        let Some((target, _)) = read
            .split_once(" = _mm_cvtss_f32((__m128)__result_xmm0());")
            .or_else(|| read.split_once(" = _mm_cvtsd_f64((__m128d)__result_xmm0());"))
            .filter(|(target, rest)| rest.trim().is_empty() && !target.contains(';'))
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
        let bits = if read.contains("_mm_cvtss_f32") {
            32
        } else {
            64
        };
        if (call.split('(').next())
            .and_then(super::calls::library_scalar)
            .is_some_and(|stated| stated != bits)
        {
            continue;
        }
        // `if (c) f(x);`
        let head = call.split('(').next().unwrap_or_default();
        if head.contains(' ') || matches!(head, "if" | "while" | "for" | "switch") {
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

/// Puts a call and the read of its result that the type layer wrote behind it
/// ([`OTHER_RESULT`]) on lines of their own, and the braces of `if (c) { f(s);
/// v1 = ..; }`: a line with a read is nothing else then.
fn split_results(lines: &mut Vec<String>) {
    let mut at = 0;
    while at < lines.len() {
        let line = &lines[at];
        let marked = line.strip_suffix(OTHER_RESULT);
        if let Some(block) = marked.and_then(|text| text.strip_suffix(" }")) {
            let indent = &line[..line.len() - line.trim_start().len()];
            let body = crate::types::present::calls::body_start(line);
            if let Some(end) = block.rfind("; ").filter(|end| body + 2 <= *end) {
                let split = [
                    format!("{}{{", &line[..body]),
                    format!("{indent}    {}", &block[body + 2..=end]),
                    format!("{indent}    {}{OTHER_RESULT}", &block[end + 2..]),
                    format!("{indent}}}"),
                ];
                lines.splice(at..=at, split);
                at += 3;
            }
        // The read has no `; ` in it, whatever strings the call has.
        } else if let Some(end) = marked.and_then(|text| text.rfind("; ")) {
            let indent = &line[..line.len() - line.trim_start().len()];
            let read = format!("{indent}{}", &line[end + 2..]);
            lines[at].truncate(end + 1);
            lines.insert(at + 1, read);
            at += 1;
        }
        at += 1;
    }
}

/// Takes [`OTHER_RESULT`] off the lines.
fn drop_other_result(lines: &mut [String]) {
    for line in lines {
        if let Some(kept) = line.strip_suffix(OTHER_RESULT) {
            line.truncate(kept.len());
        }
    }
}

/// Whether the identifier that ends at `at` is a keyword (`if (`, `while
/// (`), not a called name.
fn keyword_before(line: &str, at: usize) -> bool {
    let start = crate::ident::after_last(&line[..at], |c: char| {
        !c.is_ascii_alphanumeric() && c != '_'
    });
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
        let line = ["/*double*/ ", "/*float*/ ", "/*xmm0*/ "]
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

/// Takes the mark off each parameter the declaration has as a `float` that no
/// call shows (`float xmm1 /*~*/`): their names and positions. The passes of
/// [`rewrite`] read the declaration without it.
fn unmark_floats(lines: &mut [String]) -> Vec<(String, usize)> {
    let mut marked = Vec::new();
    let Some(at) = declaration(lines) else {
        return marked;
    };
    let mark = format!(" {MARKER}");
    let mut from = 0;
    while let Some(end) = lines[at][from..].find(&mark).map(|found| from + found) {
        from = end;
        let name = crate::ident::after_last(&lines[at][..end], |c: char| {
            !c.is_ascii_alphanumeric() && c != '_'
        });
        if name < end && lines[at][..name].ends_with("float ") {
            let position = lines[at][..name].matches(", ").count();
            marked.push((lines[at][name..end].to_owned(), position));
            lines[at].replace_range(end..end + mark.len(), "");
        } else {
            from += mark.len();
        }
    }
    marked
}

/// Where the marks of `floats` ([`unmark_floats`]) go in the declaration
/// `header`: behind each that is still a `float`, by its name, or by its
/// position where a pass gave it another.
fn float_marks(header: &str, floats: &[(String, usize)]) -> Vec<usize> {
    let mut ends: Vec<usize> = (floats.iter())
        .filter_map(|(name, position)| {
            let named = parameter_place(header, name).map(|place| (place, place + name.len()));
            let (place, end) = named.or_else(|| {
                let from = header.find('(')? + 1;
                let part = header[from..].split(", ").nth(*position)?;
                let start = part.as_ptr() as usize - header.as_ptr() as usize;
                let end = start + part.trim_end_matches(") {").len();
                Some((header[..end].rfind(' ')? + 1, end))
            })?;
            header[..place].ends_with("float ").then_some(end)
        })
        .collect();
    ends.sort_unstable();
    ends.dedup();
    ends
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

/// Puts the `extern` declarations of globals only an address names, one a
/// line, on one for each type: `extern const char *g_5010, *g_5028;`. A
/// table a function fills would have hundreds of lines before its code.
fn join_unnamed(lines: &mut Vec<String>) {
    let mut first: Vec<(String, usize)> = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let found = lines[at]
            .strip_prefix("    extern ")
            .and_then(|line| line.strip_suffix(';'))
            .and_then(|line| {
                let (ty, name) = line.split_once("*g_")?;
                (ty.ends_with(' ') && name.bytes().all(|byte| byte.is_ascii_hexdigit()))
                    .then(|| (ty.to_owned(), name.to_owned()))
            });
        let Some((ty, name)) = found else {
            at += 1;
            continue;
        };
        match first.iter().find(|(known, _)| *known == ty) {
            Some(&(_, place)) => {
                let end = lines[place].len() - 1;
                lines[place].insert_str(end, &format!(", *g_{name}"));
                lines.remove(at);
            }
            None => {
                first.push((ty, at));
                at += 1;
            }
        }
    }
}

/// Puts the variables of each type on a line of their own where the types
/// applied put several on one: `uint64_t v1, v4; struct T *v2;`. What reads
/// declarations here takes one type for a line.
fn own_types(lines: &mut Vec<String>) {
    let Some(at) = declaration(lines) else {
        return;
    };
    let mut at = at + 1;
    while at < lines.len() && lines[at] != "}" {
        if let Some(own) = several_types(&lines[at]) {
            let count = own.len();
            lines.splice(at..=at, own);
            at += count;
        } else {
            at += 1;
        }
    }
}

/// Whether `text` has one of `wanted` outside the template arguments of a
/// class's name (`struct Node<bool (*)(int)> *v1`).
fn outside_arguments(text: &str, wanted: [char; 2]) -> bool {
    let mut depth = 0usize;
    text.chars().any(|c| {
        depth += usize::from(c == '<');
        depth = depth.saturating_sub(usize::from(c == '>'));
        depth == 0 && wanted.contains(&c)
    })
}

/// The declarations of a line of nothing but several of them, each as a line.
pub(super) fn several_types(line: &str) -> Option<Vec<String>> {
    const NO_TYPE: [&str; 12] = [
        "extern", "return", "goto", "if", "else", "for", "while", "do", "switch", "case",
        "default", "break",
    ];
    let text = line.trim_start();
    let indent = &line[..line.len() - text.len()];
    let list = text.strip_suffix(';').filter(|list| list.contains("; "))?;
    list.split("; ")
        .map(|one| {
            let first = one.split(' ').next()?;
            let name = one.rfind(|c: char| !c.is_ascii() || !ident_byte(c as u8))?;
            (one.len() > name + 1
                && first.len() < one.len()
                && first.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && !NO_TYPE.contains(&first)
                && !one.contains(['=', ';', '"', '/'])
                && !outside_arguments(one, ['(', ')']))
            .then(|| format!("{indent}{one};"))
        })
        .collect()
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
    // `f(x)`, `(*f)(x)`, `f<int>(x)`, `v1[2](x)`; `operator delete[](x)` and
    // the like need no name before the bracket.
    let calls = bytes.iter().enumerate().any(|(at, &byte)| {
        byte == b'('
            && at > 0
            && (ident_byte(bytes[at - 1]) || matches!(bytes[at - 1], b')' | b']' | b'>'))
    }) || !identifier_places(expression, "operator", &code_ranges(expression))
        .is_empty();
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

/// Whether `expression` may go, or move into a comment, and the text still
/// does what it did: it is [`commentable`] and reads no memory. A compiler
/// keeps a read nobody uses only for its effect (a volatile one). One that
/// names a register the text does not declare goes too, as code with it does
/// not compile. `own` are the function's [`own_values`].
fn passive(expression: &str, own: &[String]) -> bool {
    commentable(expression)
        && (!super::unread_text::reads(expression, own)
            || super::unread_text::undeclared(expression, own))
}

/// Starts the line that says what a return type rests on.
const RETURN_TYPE: &str = "// return type: ";

/// What that line says of a value the default view takes for a possible
/// leftover, as the check of the stack cookie stands before the return.
const SET_FOR_RETURN: &str = "unknown (RAX set for the return, before the stack-cookie check";

/// The inferred-return-type guess on the whole function `lines`: 1 when
/// made. `sets_result`: [`super::stack_floor::StackFacts::sets_result`].
fn inferred_return(lines: &mut Vec<String>, sets_result: bool) -> usize {
    let Some(at) = declaration(lines) else {
        return 0;
    };
    let Some(rest) = lines[at].strip_prefix(UNCLAIMED).map(str::to_owned) else {
        return 0;
    };
    // The returns show the whole register, which is no double.
    if rest.starts_with("/*xmm0*/ ") {
        return 0;
    }
    // They give two registers: the callers took one.
    if rest.starts_with("zw_") {
        return 0;
    }
    // The returns show RAX: under a number they stay marked.
    let integer = ["uint64_t ", "int64_t ", "uint32_t ", "int32_t "]
        .iter()
        .any(|shown| rest.starts_with(shown));
    let Some(line) = return_type_line(&lines[..at]) else {
        return 0;
    };
    // What the code set for the return alone is no leftover, whether or not a
    // caller in the image reads it.
    let left_over = format!("; {}", super::left_over::EVIDENCE);
    let set = (line.strip_prefix("inferred void ("))
        .or(line
            .strip_prefix("unknown (")
            .filter(|why| why.contains(&left_over)))
        .filter(|_| sets_result && integer)
        .map(|why| format!("{SET_FOR_RETURN}; {}", why.replacen(&left_over, "", 1)));
    let Some(ty) = (set.as_ref().map(|_| "integer"))
        .or_else(|| line.strip_prefix("inferred ")?.split(' ').next())
    else {
        return 0;
    };
    let ty = match ty {
        "void" => "void",
        "integer" => "uint64_t",
        // `double` stands for a number of unknown width.
        "double" if rest.starts_with("float ") => "float",
        "float" if integer || rest.starts_with("float ") || rest.starts_with("auto ") => "float",
        "double"
            if integer
                || ["double ", "auto ", "/*double*/ "]
                    .iter()
                    .any(|shown| rest.starts_with(shown)) =>
        {
            "double"
        }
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
        if integer && ty != "uint64_t" || !line.contains(UNCLAIMED) {
            continue;
        }
        let found = returns(line);
        let mut text = line.clone();
        for (returned, range) in found.into_iter().rev() {
            let expression = match returned {
                Returned::Value(expression) => expression,
                Returned::Constant if set.is_some() => line[range.clone()].trim(),
                _ => continue,
            };
            let Some(value) = expression.strip_prefix(UNCLAIMED) else {
                continue;
            };
            let replaced = if ty != "uint64_t" {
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
    if let Some(why) = set
        && let Some(line) = (lines[..at].iter_mut()).find(|line| line.starts_with(RETURN_TYPE))
    {
        *line = format!("{RETURN_TYPE}{why}");
    }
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
    lines.iter().find_map(|line| line.strip_prefix(RETURN_TYPE))
}

/// The likely-void guess on the whole function `lines`: 1 when made.
fn likely_void(lines: &mut Vec<String>) -> usize {
    const TYPE: &str = "uint64_t ";
    /// Every exit hands on what a call leaves in RAX and XMM0.
    const EITHER: &str = "/*?*/ auto ";
    let Some(at) = declaration(lines) else {
        return 0;
    };
    // A declaration that claims no return type (`/*?*/`) is guessed the
    // same way.
    let declared = lines[at].strip_prefix(UNCLAIMED).unwrap_or(&lines[at]);
    let either = lines[at].strip_prefix(EITHER);
    let Some(rest) = either.or(declared.strip_prefix(TYPE)) else {
        return 0;
    };
    let (either, rest) = (either.is_some(), rest.to_owned());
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
    if either {
        return 0;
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
    let own = own_values(lines);
    let mut out = Vec::with_capacity(body.len());
    for line in &lines[body.clone()] {
        let found = returns(line);
        let several = found.len() > 1;
        let mut text = line.clone();
        let mut read = None;
        for (returned, range) in found.into_iter().rev() {
            if let Returned::Value(expression) = returned {
                let expression = expression.strip_prefix(UNCLAIMED).unwrap_or(expression);
                if !commentable(expression) {
                    continue;
                }
                let alone = super::unread_text::read_alone(expression, &own);
                let stays = alone.is_some();
                read = alone
                    .filter(|_| !several)
                    .and_then(|read| super::unread_text::stated(line, range.clone(), &read));
                let named = super::unread_text::undeclared(expression, &own);
                if read.is_none() && (!stays || named) {
                    text.replace_range(range, &format!(" /*~ {expression} */"));
                }
            }
        }
        match read {
            Some(lines) => out.extend(lines),
            None => out.push(text),
        }
    }
    lines.splice(body, out);
    1
}

/// `expression` as RAX with only its low byte written,
/// `(upper & 0xffffffffffffff00) | low`: (upper, low).
pub(crate) fn byte_merge(expression: &str) -> Option<(&str, &str)> {
    low_merge(expression, " & 0xffffffffffffff00")
}

/// `expression` as a register with only the low part written that the mask
/// in `kept` leaves out, `(upper & mask) | low`: (upper, low).
pub(crate) fn low_merge<'a>(expression: &'a str, kept: &str) -> Option<(&'a str, &'a str)> {
    if !expression.starts_with('(') {
        return None;
    }
    let close = closing(expression, 0, &code_ranges(expression))?;
    let upper = expression[1..close].strip_suffix(kept)?;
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
/// the parameter's width, and only where `upper` has no effect of its own to
/// drop: a call, or a read of memory. A compiler writes only the low byte of
/// a `bool` or `char` argument, and both x86-64 conventions leave the bits
/// above it undefined; the callee
/// may still see them, which the comment says. So is a variable given such a
/// value, `v5 = (unknown_rdx_X & 0xffffffffffffff00) | 1;`, whose upper bits
/// an earlier call left in an argument register: no source says what they
/// are. Returns the number of values changed.
fn byte_arguments(lines: &mut [String]) -> usize {
    let mut changed = bytes_over_unknown(lines);
    let own = own_values(lines);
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
            let unknown = |argument: &&str| without_notes(argument).trim() == "?";
            if !line[close + 1..].starts_with(INFERRED) && !shown.iter().any(unknown) {
                continue;
            }
            for argument in shown {
                let Some((upper, low)) = byte_merge(argument) else {
                    continue;
                };
                if !passive(upper, &own) {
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

/// Whether `expression` has a value below 0x100 as it is written: a
/// comparison, or a byte loaded, `*(uint8_t*)(v1 + 8)`.
fn below_0x100(expression: &str) -> bool {
    let expression = without_notes(expression);
    let expression = expression.trim();
    let ranges = code_ranges(expression);
    if let Some(address) = expression.strip_prefix("*(uint8_t*)") {
        let open = expression.len() - address.len();
        if address.bytes().all(ident_byte)
            || address.starts_with('(')
                && closing(expression, open, &ranges) == Some(expression.len() - 1)
        {
            return true;
        }
    }
    // The operators outside brackets, each between spaces.
    let (mut compares, mut operators) = (false, false);
    let mut at = 0;
    while at < expression.len() {
        let byte = expression.as_bytes()[at];
        if !in_code(&ranges, at) {
            return false;
        }
        if matches!(byte, b'(' | b'[') {
            // `closing` knows round brackets alone.
            let close = if byte == b'(' {
                closing(expression, at, &ranges)
            } else {
                expression[at..].find(']').map(|close| at + close)
            };
            let Some(close) = close else {
                return false;
            };
            at = close + 1;
            continue;
        }
        if byte == b' ' {
            operators = true;
            match expression[at + 1..].split(' ').next().unwrap_or_default() {
                "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" => compares = true,
                // These bind less than a comparison.
                "&" | "|" | "^" | "?" | ":" | "=" => return false,
                _ => {}
            }
        }
        if matches!(byte, b',' | b']' | b')') {
            return false;
        }
        at += 1;
    }
    compares || expression.starts_with('!') && !operators
}

/// The byte-result guess on the whole function `lines`: 1 when made. A return
/// whose upper bits come from memory keeps its expression: the read has an
/// effect of its own where nothing else uses it, and C takes the low byte of
/// it for the declared type.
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
    let own = own_values(lines);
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
                        // Of an `int32_t` variable: conversions, no call.
                        let upper = upper
                            .strip_prefix("(uint64_t)(uint32_t)")
                            .filter(|name| name.bytes().all(ident_byte))
                            .unwrap_or(upper);
                        if !commentable(&without_notes(upper)) {
                            return 0;
                        }
                        merges += 1;
                        match passive(&without_notes(upper), &own) {
                            true => format!(" {low}"),
                            false => format!(" {expression}"),
                        }
                    } else if !expression.is_empty() && expression.bytes().all(ident_byte) {
                        match super::unread_text::held_as_byte(&lines[body.clone()], expression) {
                            Some(true) => {
                                merges += 1;
                                format!(" (uint8_t){expression}")
                            }
                            Some(false) => format!(" (uint8_t){expression}"),
                            None => return 0,
                        }
                    } else if expression.starts_with("(uint8_t)")
                        || ends_in_call(expression)
                        || below_0x100(expression)
                    {
                        // A callee's result handed on: C converts it to the
                        // declared type. The others fit it.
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

/// The readable guess that a function declared `uint64_t` returns a pointer:
/// every return gives a name declared a pointer, the address of a member of
/// what one points to, or 0, and one at least is not 0. It is declared
/// `void *`, of which `+ 8` in a caller's text counts bytes as it does of the
/// number there. A function whose parameters have names is left alone: a
/// signature gives them, and with them the return type. So is one that may
/// return two registers, and one some exit of which the text does not show.
/// 1 when made.
fn pointer_result(lines: &mut [String]) -> usize {
    const CAST: &str = "(uint64_t)";
    let Some(at) = declaration(lines) else {
        return 0;
    };
    let Some(rest) = lines[at].strip_prefix("uint64_t ") else {
        return 0;
    };
    let rest = rest.strip_prefix("/*~*/ ").unwrap_or(rest).to_owned();
    if !nameless(&rest) {
        return 0;
    }
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return 0;
    };
    let end = at + 1 + end;
    if return_type_line(&lines[..at])
        .is_some_and(|line| line.contains(super::return_type::PAIR_EVIDENCE))
        || lines[at + 1..end].iter().any(|line| leaves_unseen(line))
    {
        return 0;
    }
    let types = super::declared_types::declared_types(&lines[..end]);
    let pointer = |name: &str| {
        types.get(name).is_some_and(|ty| {
            ty.as_deref().is_some_and(|ty| {
                ty.ends_with('*')
                    && !ty.contains(['(', '&', '['])
                    && !ty
                        .split([' ', '*'])
                        .any(|word| word == "const" || word == "volatile")
            })
        })
    };
    let mut edits: Vec<(usize, Range<usize>)> = Vec::new();
    for (index, line) in lines.iter().enumerate().take(end).skip(at + 1) {
        if line.trim_start().starts_with("//") {
            continue;
        }
        for (returned, range) in returns(line) {
            match returned {
                Returned::Constant if line[range.clone()].trim() == "0" => {}
                Returned::Value(expression) => {
                    let Some(value) = expression.strip_prefix(CAST) else {
                        return 0;
                    };
                    // `v1` or `&v1->field_8`, nothing after it.
                    let given = match value.strip_prefix('&') {
                        Some(member) => member.split_once("->").is_some_and(|(name, path)| {
                            pointer(name)
                                && !path.is_empty()
                                && path.bytes().all(|byte| ident_byte(byte) || byte == b'.')
                        }),
                        None => pointer(value),
                    };
                    if !given {
                        return 0;
                    }
                    let from = expression.as_ptr() as usize - line.as_ptr() as usize;
                    edits.push((index, from..from + CAST.len()));
                }
                Returned::Nothing | Returned::Constant => return 0,
            }
        }
    }
    if edits.is_empty() {
        return 0;
    }
    for (index, range) in edits.into_iter().rev() {
        lines[index].replace_range(range, "");
    }
    lines[at] = format!("void * {MARKER} {rest}");
    1
}

/// Whether `line` leaves the function where the text does not say what it
/// returns: a jump not followed, or one into another part.
fn leaves_unseen(line: &str) -> bool {
    let ranges = code_ranges(line);
    ["__jump_", "__continue_in", "__unknown_continuation("]
        .iter()
        .any(|exit| (line.match_indices(exit)).any(|(at, _)| in_code(&ranges, at)))
}

/// Whether the declaration `rest`, from the function's name on, shows no sign
/// of a signature: its parameters have the names of their registers and stack
/// slots, or are the `this` a note says the class of; without parameters the
/// function has no name either.
fn nameless(rest: &str) -> bool {
    const REGISTERS: [&str; 6] = ["rcx", "rdx", "r8", "r9", "rdi", "rsi"];
    let ranges = code_ranges(rest);
    let place = |name: &str| (identifier_places(rest, name, &ranges).into_iter()).next_back();
    let Some(list) = rest
        .strip_suffix(") {")
        .and_then(|list| list.rfind('(').map(|open| &list[open + 1..]))
    else {
        return false;
    };
    if list.is_empty() {
        return rest.starts_with("sub_");
    }
    super::stack_objects::without_comments(list)
        .split(',')
        .all(|parameter| {
            let name = parameter
                .trim_end()
                .rsplit([' ', '*'])
                .next()
                .unwrap_or_default();
            REGISTERS.contains(&name)
                || ["xmm", "stack_"]
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
                || name == "this"
                    && place("this").is_some_and(|at| rest[at + "this".len()..].starts_with(" /*"))
        })
}

/// Whether `expression` is one call, perhaps in parentheses.
fn ends_in_call(expression: &str) -> bool {
    super::unread_text::single_call(super::unread_text::unwrapped(expression))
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
            "{indent}for ({}{variable} = {}; {variable} < {end} {MARKER}; {variable} = {variable} + 1{}) {{",
            found.declared,
            found.first,
            if found.unsigned { "u" } else { "" }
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
    /// Whether the step spells its constant `1u`.
    unsigned: bool,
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
    {
        return None;
    }
    // `v + 1u` of an `int32_t v`.
    let unsigned = step == format!("{variable} = {variable} + 1u;");
    if !unsigned && step != format!("{variable} = {variable} + 1;") {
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
        unsigned,
    })
}
