//! What a function's return type rests on (x86-64 System V and Microsoft
//! x64, docs/pseudocode-semantics.md "Return types").
//!
//! The registers a function leaves at its returns often allow more than one
//! source type: RAX may hold a leftover of other work (`void`) or a result,
//! XMM0 may hold a double a call left or the function's own first
//! floating-point argument unchanged (`double f(double a) { return a; }`
//! compiles to `ret`, as `void f(void)` does). Where the code alone decides,
//! the return type is `proven`; where it does not, the callers' reads pick
//! one (`inferred`, [`super::return_uses::CallerIndex::result_use`]) or
//! nothing does (`unknown`). An inferred or unknown return type is no error
//! in the body: the text keeps the body's status, shows what the registers
//! hold unclaimed (`/*?*/` on the header and the returns) and says what the
//! type rests on in a `// return type:` line before the header; the
//! readable view (`super::guesses`) prints the inferred type.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::calls::{Callee, CalleeSource};
use super::hir::{Function, IssueKind, Op, RetLoc, Target, Terminator, ValueId, VarId};
use super::return_uses::{RegisteredAs, UnreadResult};
use crate::ir::{CallConvention, ControlTarget, Effect, FunctionIr};

/// How far the code proves a function's return type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReturnTypeStatus {
    /// The code (or a documented prototype) decides it.
    Proven,
    /// The code allows several types and the callers' reads pick one.
    Inferred,
    /// The code allows several types and nothing picks one.
    Unknown,
}

/// A function's return type as the structured output reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReturnType {
    pub status: ReturnTypeStatus,
    /// The type the evidence gives where the text does not claim it
    /// (`void`, `integer`, `float`, `double`).
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub ty: Option<String>,
    /// What the code allows and what the callers show.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub evidence: String,
}

/// What the text prints for a function's return type, besides
/// [`ReturnType`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub stored: ReturnType,
    /// The `// return type:` line before the header.
    pub line: Option<String>,
    /// The header and the integer returns are marked `/*?*/`: the text
    /// shows what the registers hold and claims no type.
    pub mark: bool,
    /// A float header and its returns are marked too: the type is unknown,
    /// the callers say `void`, or the result may span two registers (RAX:RDX,
    /// XMM0:XMM1) of which the text shows one.
    pub floats: bool,
}

/// The evidence of a two-register System V result.
pub(super) const PAIR_EVIDENCE: &str = "may hold a two-register result";

/// The evidence of a result the function's prototype states.
const STATED_EVIDENCE: &str = "the prototype states it";

/// Whether the prototype states a `float` or `double` result and the text
/// shows it at every exit: XMM0 at a return, and at a tail call what the
/// callee leaves there, unless the callee is known to leave XMM0 alone.
fn states_every_result(
    function: &Function,
    callees: &dyn CalleeSource,
    convention: Option<CallConvention>,
) -> bool {
    super::emit::stated_bits(function).is_some()
        && function.blocks.iter().all(|block| match &block.term {
            Terminator::Return {
                values,
                target: None,
                ..
            } => matches!(
                super::emit::returned_at(function, values),
                Some((RetLoc::Vector(_), _))
            ),
            Terminator::TailCall { site, .. } => match (&site.target, convention) {
                (Target::Direct { address }, Some(convention)) => {
                    !super::tail_results::left_alone(callees, *address, convention).1
                }
                _ => true,
            },
            _ => true,
        })
}

impl Claim {
    /// Whether the type is the one the function's prototype states
    /// ([`states_every_result`]).
    pub(crate) fn is_stated(&self) -> bool {
        self.stored.status == ReturnTypeStatus::Proven && self.stored.evidence == STATED_EVIDENCE
    }

    /// The claim with an unknown type always told: the line, and the
    /// header and returns marked, a float header too, so that a plain
    /// header is a proven or inferred type.
    pub(crate) fn marked_if_unknown(mut self) -> Self {
        if self.stored.status == ReturnTypeStatus::Unknown {
            let evidence = &self.stored.evidence;
            self.line
                .get_or_insert_with(|| format!("// return type: unknown ({evidence})"));
            self.mark = true;
            self.floats = true;
        }
        self
    }

    /// Whether no caller reads a result: whatever RAX holds then, none is lost.
    pub(crate) fn inferred_void(&self) -> bool {
        self.stored.status == ReturnTypeStatus::Inferred
            && self.stored.ty.as_deref() == Some("void")
    }

    /// The claim of a function [`returns_rax_of_another`] is so for.
    pub(crate) fn rax_or_xmm0() -> Self {
        let evidence = "RAX as it was before a call that does not write it, or XMM0 as that \
                        call leaves it"
            .to_owned();
        Self {
            line: Some(format!("// return type: unknown ({evidence})")),
            stored: ReturnType {
                status: ReturnTypeStatus::Unknown,
                ty: None,
                evidence,
            },
            mark: true,
            floats: true,
        }
    }

    const OF_THE_LAST_CALL: &str = "XMM0 as it was before a call that does not write it, or RAX as that \
                                    call leaves it";

    /// What the text does not show under [`Self::rax_of_the_last_call`]: it
    /// returns XMM0, and nothing tells that value from the result of the
    /// last call, which it drops.
    pub(crate) fn unshown(&self) -> Option<&'static str> {
        (self.stored.evidence == Self::OF_THE_LAST_CALL).then_some(
            "the result may be what the last call leaves in RAX: the text returns XMM0 as it was \
             before that call",
        )
    }

    /// The claim of a function whose returns show XMM0 from before a call
    /// that writes RAX alone ([`rax_of_a_later_call`]).
    fn rax_of_the_last_call() -> Self {
        let evidence = Self::OF_THE_LAST_CALL.to_owned();
        Self {
            line: Some(format!("// return type: unknown ({evidence})")),
            stored: ReturnType {
                status: ReturnTypeStatus::Unknown,
                ty: None,
                evidence,
            },
            mark: true,
            floats: true,
        }
    }

    fn proven() -> Self {
        Self::proven_by(String::new())
    }

    fn proven_by(evidence: String) -> Self {
        Self {
            stored: ReturnType {
                status: ReturnTypeStatus::Proven,
                ty: None,
                evidence,
            },
            line: None,
            mark: false,
            floats: false,
        }
    }
}

/// Whether a return shows, as an integer, the result of a direct call whose
/// callee never writes RAX (`CalleeSource::left_alone`): it is no such
/// result. The callee's is in XMM0, if it has one, and RAX is what the
/// function had there before the call.
pub(crate) fn returns_rax_of_another(function: &Function, callees: &dyn CalleeSource) -> bool {
    function.blocks.iter().any(|block| {
        let Terminator::Return {
            values,
            target: None,
            ..
        } = &block.term
        else {
            return false;
        };
        let Some((RetLoc::Integer(_), value)) = super::emit::returned_at(function, values) else {
            return false;
        };
        let (Op::CallResult { call, .. } | Op::Result { of: call, .. }) = function.value(value).op
        else {
            return false;
        };
        let Op::Call(site) = &function.value(call).op else {
            return false;
        };
        let (super::hir::Target::Direct { address }, Some(convention)) =
            (site.target, site.convention)
        else {
            return false;
        };
        super::tail_results::left_alone(callees, address, convention).0
    })
}

/// The tail calls of `function` to a callee that never writes XMM0
/// (`CalleeSource::left_alone`): `if (c) note(p); return x;` jumps to `note`
/// with `x` in XMM0. What the function returns there is no result of the
/// callee.
pub(crate) fn kept_over_tail_calls(
    function: &Function,
    callees: &dyn CalleeSource,
) -> Vec<super::hir::BlockId> {
    let kept = |term: &Terminator| {
        let Terminator::TailCall { site, .. } = term else {
            return false;
        };
        let (super::hir::Target::Direct { address }, Some(convention)) =
            (site.target, site.convention)
        else {
            return false;
        };
        super::tail_results::left_alone(callees, address, convention).1
    };
    (function.blocks.iter().zip(0..))
        .filter(|(block, _)| kept(&block.term))
        .map(|(_, id)| id)
        .collect()
}

/// The first tail call of `function` to a callee that never writes RAX
/// (`CalleeSource::left_alone`): `return q;` with `q` in RAX may end in one,
/// and its callee gives no such result.
pub(crate) fn tail_call_over_rax(function: &Function, callees: &dyn CalleeSource) -> Option<u64> {
    function.blocks.iter().find_map(|block| {
        let Terminator::TailCall { site, .. } = &block.term else {
            return None;
        };
        let (super::hir::Target::Direct { address }, Some(convention)) =
            (site.target, site.convention)
        else {
            return None;
        };
        let last = (block.first_insn + block.insn_count).checked_sub(1)?;
        super::tail_results::left_alone(callees, address, convention)
            .0
            .then(|| function.insns[last as usize].address)
    })
}

/// Whether every exit of `function` is a return with a number in XMM0 the
/// function computed or loaded that may be the first half of a structure
/// whose second half is in RAX: a `double`, or a `float` beside 64 bits (a
/// structure of a `float` and an `int` is in RAX alone).
fn number_beside_rax(function: &Function, xmm0: VarId) -> bool {
    use super::calls::FloatLane;
    use super::emit::{FloatResult, shown_float_lane, sysv_float_result};
    function.blocks.iter().all(|block| match &block.term {
        Terminator::Return {
            values,
            target: None,
            ..
        } => values.iter().any(|&(loc, value)| {
            loc == RetLoc::Vector(xmm0)
                && sysv_float_result(function, xmm0, value) != FloatResult::None
                && match shown_float_lane(function, value) {
                    Some((_, FloatLane::Double)) => true,
                    Some((_, FloatLane::Float)) => values.iter().any(|&(loc, value)| {
                        matches!(loc, RetLoc::Integer(_)) && fills_64_bits(function, value)
                    }),
                    _ => false,
                }
        }),
        Terminator::TailCall { .. } => false,
        _ => true,
    })
}

/// Whether some path may give `value` bits above its low 32 that are not
/// known to be zero or left over.
fn fills_64_bits(function: &Function, value: ValueId) -> bool {
    let mut seen = Vec::new();
    let mut work = vec![value];
    while let Some(id) = work.pop() {
        if seen.contains(&id) {
            continue;
        }
        if seen.len() >= 64 {
            return true;
        }
        seen.push(id);
        match &function.value(id).op {
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            Op::Ext {
                signed: false, v, ..
            } if function.value(*v).bits <= 32 => {}
            // `seta al` writes a `bool`; what is above it is left over.
            Op::Insert { lo: 0, v, .. } if function.value(*v).bits < 32 => {}
            Op::Const(_)
                if super::address_constants::number(function, id)
                    .is_some_and(|constant| constant <= u128::from(u32::MAX)) => {}
            _ => return true,
        }
    }
    false
}

/// Whether on every path to the return that ends `block` the last call that
/// may write RAX writes no XMM0, and nothing writes either register after it:
/// RAX is that call's result, which `return g(k);` hands on, and XMM0 a value
/// from before it, which `g(k); return x;` returns.
fn rax_of_a_later_call(function: &Function, ir: &FunctionIr, block: &super::hir::Block) -> bool {
    const BOUND: usize = 512;
    let Some(last) = (block.insn_count.checked_sub(1))
        .and_then(|last| function.insns.get((block.first_insn + last) as usize))
    else {
        return false;
    };
    let mut work = vec![(last.ir_block as usize, last.ir_index as usize + 1)];
    let mut seen = HashSet::new();
    let mut steps = 0;
    while let Some((at, before)) = work.pop() {
        if !seen.insert((at, before)) {
            continue;
        }
        let Some(this) = ir.blocks.get(at) else {
            return false;
        };
        let mut found = false;
        for instruction in this.instructions[..before.min(this.instructions.len())]
            .iter()
            .rev()
        {
            steps += 1;
            if steps > BOUND {
                return false;
            }
            let calls = (instruction.effects.iter())
                .any(|effect| matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }));
            if calls {
                let kept = match crate::callee_effects::kept_call(&instruction.effects) {
                    Some(_) => crate::callee_effects::kept_registers(&instruction.effects),
                    None => return false,
                };
                if !kept.contains(&"xmm0") {
                    return false;
                }
                if kept.contains(&"rax") {
                    continue;
                }
                found = true;
                break;
            }
            for effect in &instruction.effects {
                let Some((_, writes)) = crate::ssa::effect_variables(effect, ir.schema_version)
                else {
                    return false;
                };
                if writes.iter().any(|variable| {
                    matches!(variable, crate::ssa::Variable::Register { root }
                        if root == "rax" || root == "xmm0")
                }) {
                    return false;
                }
            }
        }
        if found {
            continue;
        }
        if this.start == ir.entry {
            return false;
        }
        let from = work.len();
        work.extend(
            (ir.blocks.iter().enumerate())
                .filter(|(_, earlier)| earlier.successors.contains(&this.start))
                .map(|(position, _)| (position, usize::MAX)),
        );
        if work.len() == from {
            return false;
        }
    }
    true
}

/// The C runtime alone calls the function, as `void (*)(void)`
/// (`return_uses::Registration`), every jump to its entry is its own, every
/// exit is recovered, no exit hands back a value the code wrote for it
/// alone (an `int` function cast into a startup table) and the image
/// documents no prototype for it: what its exits leave is no result
/// ([`forget_result`]).
pub(crate) fn registered_void(
    function: &Function,
    ir: &FunctionIr,
    callees: &dyn CalleeSource,
    answer: &UnreadResult,
) -> bool {
    registration(function, answer) == Some(RegisteredAs::Void)
        && !super::return_uses::writes_result_for_return(ir)
        && !function.blocks.iter().any(|block| match &block.term {
            Terminator::Unrecovered { .. } => true,
            Terminator::IndirectJump { targets, .. } => targets.is_empty(),
            _ => false,
        })
        && !callees
            .prototype(&Callee::Address(function.entry))
            .and_then(super::calls::Prototype::of_integers)
            .is_some_and(|prototype| !prototype.from_itanium_symbol())
}

/// The type the C runtime calls the function as, when it alone calls it
/// and every jump to the entry is the function's own.
fn registration(function: &Function, answer: &UnreadResult) -> Option<RegisteredAs> {
    let registration = answer.registered.as_ref()?;
    answer
        .jumps
        .iter()
        .all(|jump| function.insns.iter().any(|insn| insn.address == *jump))
        .then_some(registration.returns)
}

/// What the C runtime's registration of the function says, for the
/// evidence.
fn registered_evidence(answer: &UnreadResult) -> String {
    let Some(registration) = &answer.registered else {
        return String::new();
    };
    let ty = match registration.returns {
        RegisteredAs::Void => "void (*)(void)",
        RegisteredAs::Int => "int (*)(void)",
    };
    format!(
        "called only by the C runtime, which takes it as {ty} ({})",
        registration.with.join(", ")
    )
}

/// Leave the function's exits without a result: the integer and vector
/// return registers they observe, and the floating-point results the text
/// would otherwise miss.
pub(crate) fn forget_result(function: &mut Function) {
    for block in &mut function.blocks {
        if let Terminator::Return { values, .. } = &mut block.term {
            values.retain(|(loc, _)| !matches!(loc, RetLoc::Integer(_) | RetLoc::Vector(_)));
        }
    }
    function.issues.retain(|issue| {
        !matches!(
            issue.kind,
            IssueKind::FloatReturnNotRendered | IssueKind::X87ReturnNotRendered
        )
    });
    function.ambiguous_returns.clear();
    function.forwarded_returns.clear();
    function.recount();
}

/// The evidence that the text's RAX is what XMM0 holds, in front of `EAX` or
/// `RAX`: the typed view takes the bits of a number returned there for the
/// result of a `float` or `double` prototype.
pub(crate) const BITS_IN_BOTH: &str = ", the same bits as ";

/// How many low bytes, 4 or 8, RAX and XMM0 have in common at every return.
fn bits_in_both(function: &Function) -> Option<u32> {
    let xmm0 = register(function, "xmm0")?;
    let mut common = Some(8);
    let mut any = false;
    for block in &function.blocks {
        let Terminator::Return { values, target, .. } = &block.term else {
            if matches!(block.term, Terminator::TailCall { .. }) {
                return None;
            }
            continue;
        };
        if target.is_some() {
            return None;
        }
        let held = |float: bool| {
            values.iter().find_map(|&(loc, value)| match loc {
                RetLoc::Integer(var) if !float => {
                    super::summary::returned_value(function, var, value).then_some(value)
                }
                RetLoc::Vector(var) if float && var == xmm0 => Some(value),
                _ => None,
            })
        };
        let (rax, xmm) = (held(false)?, held(true)?);
        let same = |size: u32| low_source(function, rax, size) == low_source(function, xmm, size);
        any = true;
        common = [8, 4]
            .into_iter()
            .find(|&size| Some(size) <= common && same(size));
        common?;
    }
    common.filter(|_| any)
}

/// The value and its bit from which the low `size` bytes of `id` come,
/// through extensions, slices and writes of parts.
fn low_source(function: &Function, mut id: ValueId, size: u32) -> (ValueId, u32) {
    let wide = 8 * size;
    let mut at = 0;
    for _ in 0..16 {
        let bits = |v: ValueId| u32::from(function.value(v).bits);
        match function.value(id).op {
            Op::Extract { lo, v } => {
                at += u32::from(lo);
                id = v;
            }
            Op::Ext { v, .. } if at + wide <= bits(v) => id = v,
            Op::Insert { lo, v, .. }
                if u32::from(lo) <= at && at + wide <= u32::from(lo) + bits(v) =>
            {
                at -= u32::from(lo);
                id = v;
            }
            Op::Insert { lo, into, v }
                if at + wide <= u32::from(lo) || u32::from(lo) + bits(v) <= at =>
            {
                id = into;
            }
            _ => break,
        }
    }
    (id, at)
}

/// What may be the result besides what the text shows as one.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Double {
    /// No double: XMM0 holds no value that may be one.
    No,
    /// XMM0 holds, on some path, the first floating-point argument as the
    /// function received it, never read (T1-10).
    Argument,
    /// XMM0 may hold a double a call left while RAX holds a leftover
    /// (`Function::ambiguous_returns`): the evidence it states.
    CallLeft(String),
    /// XMM0 holds a value the function also uses or that paths disagree
    /// on (`emit::FloatResult::Uncertain`).
    Value,
}

/// The result of a function that sets RAX for a return alone, against what
/// XMM0 holds at that return.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RaxResult {
    /// XMM0 holds nothing written for the return: RAX is the result.
    Alone,
    /// On some path nothing reads what the code wrote to XMM0 either: one
    /// of the two is the result and the code does not say which.
    Contended,
}

/// What a return that shows a value in RAX and that every path reaches with
/// RAX set for it alone (`pipeline::rax_set_for_the_return`) says of the
/// function's result: a compiler computes no value nothing reads, and a C
/// function returns one type. `None` where no return is so.
pub(crate) fn rax_result(
    function: &Function,
    ir: &FunctionIr,
    table: &super::calls::CallTable,
    callees: &dyn CalleeSource,
    convention: Option<CallConvention>,
) -> Option<RaxResult> {
    // MSVC leaves a copy of a value it stores in RAX of a function that
    // returns nothing (`stored_too`); GCC and clang write no register
    // nothing reads, so under System V such a copy is a result.
    let microsoft = match convention? {
        CallConvention::MicrosoftX64 => true,
        CallConvention::SysvAmd64 => false,
        _ => return None,
    };
    let mut found = None;
    for block in &function.blocks {
        let Terminator::Return {
            values,
            target: None,
            ..
        } = &block.term
        else {
            continue;
        };
        let set = values.iter().any(|&(loc, value)| {
            matches!(loc, RetLoc::Integer(var)
                if super::summary::returned_value(function, var, value)
                    && !(microsoft && stored_too(function, value)))
        }) && super::pipeline::rax_set_for_the_return(
            function, ir, table, callees, block,
        ) == Some(true);
        if set {
            if !super::pipeline::xmm0_spent(function, ir, block) {
                return Some(RaxResult::Contended);
            }
            found = Some(RaxResult::Alone);
        }
    }
    found
}

/// The return type of `function` (x86-64 System V or Microsoft x64 only):
/// see the module documentation. `answer` is the callers' answer
/// (`CallerIndex::result_use`).
/// `declared_void`: the text prints no value in RAX, its exits leaving what
/// callees declared `void` left (`readable_declarations::void_return`,
/// with its own assumption) or nothing. `None`
/// for any other convention and for a function with an exit it does not
/// recover.
pub(crate) fn classify(
    function: &Function,
    ir: &FunctionIr,
    table: &super::calls::CallTable,
    callees: &dyn CalleeSource,
    convention: Option<CallConvention>,
    answer: Option<&UnreadResult>,
    declared_void: bool,
) -> Option<Claim> {
    if !matches!(
        convention,
        Some(CallConvention::SysvAmd64 | CallConvention::MicrosoftX64)
    ) {
        return None;
    }
    let mut returns = false;
    for block in &function.blocks {
        match &block.term {
            Terminator::Return { target: None, .. } | Terminator::TailCall { .. } => {
                returns = true;
            }
            Terminator::Unrecovered { .. } => return None,
            Terminator::IndirectJump { targets, .. } if targets.is_empty() => return None,
            _ => {}
        }
    }
    // A function that never returns has no return type the code decides:
    // every declared type compiles to the same code.
    if !returns {
        let evidence = "never returns".to_owned();
        return Some(Claim {
            line: Some(format!("// return type: unknown ({evidence})")),
            stored: ReturnType {
                status: ReturnTypeStatus::Unknown,
                ty: None,
                evidence,
            },
            mark: true,
            floats: false,
        });
    }
    // A prototype the image documents for the function itself, unless
    // the function only jumps on: a `void` wrapper tail-calling a routine
    // is the same jump as the routine's stub.
    let only_tail_calls = function
        .blocks
        .iter()
        .all(|block| !matches!(block.term, Terminator::Return { target: None, .. }));
    if !only_tail_calls
        && callees
            .prototype(&Callee::Address(function.entry))
            .and_then(super::calls::Prototype::of_integers)
            .is_some_and(|prototype| !prototype.from_itanium_symbol())
    {
        return Some(Claim::proven());
    }
    // The type the C runtime calls it as, when it alone calls it: a
    // function registered as `void (*)(void)` shows no result
    // ([`forget_result`]).
    let registered = answer
        .and_then(|answer| Some((registration(function, answer)?, registered_evidence(answer))));
    if let Some((RegisteredAs::Void, evidence)) = &registered
        && answer.is_some_and(|answer| registered_void(function, ir, callees, answer))
    {
        return Some(Claim::proven_by(evidence.clone()));
    }
    let xmm0 = register(function, "xmm0");
    let (mut integer, mut certain, mut double) = (false, false, Double::No);
    // A floating-point result the text does not show makes the function
    // partial: what the code decides is not the result's type, and only the
    // callers may say more.
    let unrendered = function.issues.iter().any(|issue| {
        matches!(
            issue.kind,
            IssueKind::FloatReturnNotRendered | IssueKind::X87ReturnNotRendered
        )
    });
    for block in &function.blocks {
        let values = match &block.term {
            Terminator::Return {
                values,
                target: None,
                ..
            } => values,
            // A tail call hands on what its callee leaves.
            Terminator::TailCall { .. } => {
                integer = true;
                continue;
            }
            _ => continue,
        };
        for &(loc, value) in values {
            match loc {
                RetLoc::Integer(var) => {
                    integer |= super::summary::returned_value(function, var, value);
                }
                RetLoc::Vector(var) if Some(var) == xmm0 => {
                    if function
                        .float_result
                        .is_some_and(|settled| settled.computed)
                    {
                        certain = !function.float_result.is_some_and(|settled| settled.unsure);
                    } else if function.sysv_float_returns {
                        match super::emit::sysv_float_result(function, var, value) {
                            // A load is made for a volatile read nothing
                            // uses as well, and two numbers side by side
                            // are no `double`.
                            super::emit::FloatResult::Certain
                                if super::emit::from_a_load(function, value)
                                    || super::emit::two_halves(function, value) =>
                            {
                                if !unrendered
                                    && (double == Double::No || double == Double::Argument)
                                {
                                    double = Double::Value;
                                }
                            }
                            super::emit::FloatResult::Certain => certain = true,
                            super::emit::FloatResult::Uncertain => {
                                if double == Double::No || double == Double::Argument {
                                    double = Double::Value;
                                }
                            }
                            super::emit::FloatResult::None => {
                                if double == Double::No && received(function, var, value) {
                                    double = Double::Argument;
                                }
                            }
                        }
                    } else if super::summary::returned_value(function, var, value) {
                        // What XMM0 holds is classified as under System V
                        // (the classification names no convention): a value
                        // the function also uses, a call's, or one paths
                        // disagree on may be left there by a function that
                        // returns nothing. A load is made for a volatile
                        // read nothing uses as well.
                        let result = super::emit::sysv_float_result(function, var, value);
                        if result == super::emit::FloatResult::Certain
                            && !super::emit::from_a_load(function, value)
                        {
                            certain = true;
                        } else if !unrendered
                            && (double == Double::No || double == Double::Argument)
                        {
                            double = Double::Value;
                        }
                    } else if double == Double::No
                        && received(function, var, value)
                        && !reads_register(function, "rcx")
                    {
                        // Microsoft x64 passes the first argument in RCX
                        // or in XMM0: XMM0 is one only if RCX is not.
                        double = Double::Argument;
                    }
                }
                _ => {}
            }
        }
    }
    // System V passes the first floating-point argument in XMM0: where it
    // reaches a return untouched, the function may return it (`double
    // f(double a) { return a; }` is `ret`, as `void f(void)` is).
    if function.sysv_float_returns
        && double == Double::No
        && xmm0.is_none()
        && entry_xmm0_returned(function, callees)
    {
        double = Double::Argument;
    }
    if let Some((_, evidence)) = function.ambiguous_returns.first() {
        let more = function.ambiguous_returns.len() - 1;
        double = Double::CallLeft(if more == 0 {
            evidence.clone()
        } else {
            format!("{evidence}; {more} more returns")
        });
    }
    if declared_void {
        integer = false;
    }
    let shown = integer || (!declared_void && !function.forwarded_returns.is_empty());
    // An `int (*)(void)` the C runtime alone calls returns the value the
    // text shows.
    if let Some((RegisteredAs::Int, evidence)) = &registered
        && shown
    {
        return Some(Claim::proven_by(evidence.clone()));
    }
    let microsoft = convention == Some(CallConvention::MicrosoftX64);
    // RAX set for the return alone on every path to some return that shows
    // it ([`rax_result`]).
    let settled = integer && function.rax_result.is_some();
    // XMM0 written for the same return: the type is one of two.
    let contended = function.rax_result == Some(RaxResult::Contended);
    // A value the function wrote to RAX for a return alone is a result
    // (`return_uses::writes_dedicated_result`): a compiler removes such a
    // write from a function that returns nothing. A value it computed for
    // XMM0 alone is one in the same way.
    // Code another function starts at (one the tables name, or one this
    // function also calls), which the graph takes in where this one jumps
    // to it: what that code sets for its return is that function's result,
    // which this one hands on whatever it returns.
    let called: Vec<u64> = ir
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .flat_map(|instruction| &instruction.effects)
        .filter_map(|effect| match effect {
            Effect::Call {
                target: ControlTarget::Direct { address },
            }
            | Effect::AbiCall {
                target: ControlTarget::Direct { address },
                ..
            } => Some(*address),
            _ => None,
        })
        .collect();
    // Code below the entry, or past the padding between two functions, is
    // another function's as well, whether or not a table names it (a
    // leaf with no unwind entry the function jumps to).
    // The function's own code: the entry's block, what it falls into, and
    // any block that starts inside the span those cover or below the end
    // the image's tables declare. A block past all of them that this
    // function enters only by jumps (conditional or not), and the text
    // keeps (a folded canary check shows nothing), may be another
    // function's: a linker places a function right after one whose size is
    // a multiple of the alignment, with no padding between, and the graph
    // follows a tail jump there.
    let declared_end = callees.declared_end(ir.entry);
    let ends = |block: &crate::ir::IrBlock| {
        block
            .instructions
            .last()
            .map(|last| last.address.saturating_add(u64::from(last.size)))
    };
    // An edge the last instruction does not take by a jump: it falls
    // through (a conditional jump's next instruction, or no jump at all).
    let falls_into = |block: &crate::ir::IrBlock, start: u64| {
        block.successors.contains(&start)
            && block.instructions.last().is_some_and(|last| {
                !last.effects.iter().any(|effect| match effect {
                    Effect::Branch {
                        target: ControlTarget::Direct { address },
                        ..
                    } => *address == start,
                    Effect::Branch {
                        condition: None, ..
                    } => true,
                    _ => false,
                })
            })
    };
    // A part the tables give this function (a chained unwind row, a cold
    // part) or name as a split fragment (`.cold`) is its code.
    let mut own: HashSet<u64> = ir
        .blocks
        .iter()
        .filter(|block| {
            block.start == ir.entry
                || callees.start(block.start) == Some(super::calls::Start::Fragment)
                || callees
                    .part_owner(block.start)
                    .is_some_and(|part| part.owner == ir.entry)
        })
        .map(|block| block.start)
        .collect();
    let mut span_end = ir.entry;
    loop {
        let mut grew = false;
        for block in &ir.blocks {
            if own.contains(&block.start) {
                if let Some(end) = ends(block)
                    && end > span_end
                {
                    span_end = end;
                    grew = true;
                }
                continue;
            }
            let inside = block.start >= ir.entry
                && (block.start < span_end || declared_end.is_some_and(|end| block.start < end));
            let fallen = ir
                .blocks
                .iter()
                .any(|other| own.contains(&other.start) && falls_into(other, block.start));
            if inside || fallen {
                own.insert(block.start);
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    let shared = ir.blocks.iter().any(|block| {
        block.start != ir.entry
            && (called.contains(&block.start)
                || block.start < ir.entry
                || callees.after_padding(block.start)
                || (!own.contains(&block.start)
                    && function.blocks.iter().any(|kept| kept.start == block.start))
                || matches!(
                    callees.start(block.start),
                    Some(super::calls::Start::Function | super::calls::Start::Go)
                ))
    });
    // A proof is of the register the text shows: RAX set for the return
    // proves nothing where a return shows XMM0 (a value the emitter takes
    // for the result, RAX looking left over), and XMM0 nothing where one
    // shows RAX.
    let (mut shows_integer, mut shows_float) = (false, false);
    for block in &function.blocks {
        if let Terminator::Return {
            values,
            target: None,
            ..
        } = &block.term
        {
            match super::emit::returned_at(function, values) {
                Some((RetLoc::Integer(_), _)) => shows_integer = true,
                Some((RetLoc::Vector(_), _)) => shows_float = true,
                _ => {}
            }
        }
    }
    if !unrendered && !shows_integer && states_every_result(function, callees, convention) {
        return Some(Claim::proven_by(STATED_EVIDENCE.to_owned()));
    }
    // XMM0 computed for the return while the text shows RAX: the result
    // may be the double.
    if certain && shows_integer && !unrendered && matches!(double, Double::No | Double::Argument) {
        double = Double::Value;
    }
    // RAX set for the return while the text shows XMM0, written for it too.
    let contended_float = contended && shows_float && !unrendered;
    if contended_float && matches!(double, Double::No | Double::Argument) {
        double = Double::Value;
    }
    // The result is in XMM0, but RAX holds a value too in code another
    // function may start at: the callers decide.
    if shared
        && shown
        && certain
        && shows_float
        && !unrendered
        && function.float_result.is_some()
        && matches!(double, Double::No | Double::Argument)
    {
        double = Double::Value;
    }
    // RAX cleared alone after a call that may leave a double, in code that
    // clears call-used registers, proves no result
    // (`return_uses::unproven_rax_zeroes`).
    let integer_proof = (settled
        || (shown
            && !(microsoft && returns_a_stored_value(function))
            && super::return_uses::writes_dedicated_result(ir)))
        && (!function.sysv_float_returns
            || super::return_uses::unproven_rax_zeroes(ir, callees.clears_call_used()).is_empty());
    // System V returns a two-register result in RAX:RDX or XMM0:XMM1: a
    // second register written for the return alone leaves the type open
    // (the text shows one register).
    // A two-register result the code or the callers prove
    // (`return_uses::result_pair`): the text shows both registers.
    if let Some(proof) = function.result_pair
        && !unrendered
        && !shared
    {
        let name = proof.pair.name();
        return Some(Claim::proven_by(if proof.every_return {
            format!("{name} written for every return")
        } else {
            format!("{name} written for a return and read by a caller")
        }));
    }
    // A pair whose text cannot show both registers, or a second register
    // cleared for hardening, leaves the same: the result may be the pair.
    let known = (function.result_pair.map(|proof| proof.pair)).or(function.pair_declined);
    let pair = if let Some(known) = known {
        Some(known.name())
    } else if function.sysv_float_returns {
        super::return_uses::second_result_register(ir)
            .or_else(|| super::return_uses::hardened_second_register(ir))
    } else {
        None
    };
    // Every return that shows XMM0 comes after a call that writes RAX and not
    // XMM0, whose value the code also used for something else.
    let handed_on = certain && !shows_integer && {
        let mut shown = function.blocks.iter().filter(|block| {
            matches!(&block.term, Terminator::Return { values, target: None, .. }
            if matches!(
                super::emit::returned_at(function, values),
                Some((RetLoc::Vector(_), _))
            ))
        });
        shows_float
            && shown.all(|block| {
                rax_of_a_later_call(function, ir, block)
                    && super::pipeline::xmm0_spent(function, ir, block)
            })
    };
    if !unrendered && !shared && pair.is_none() && handed_on {
        return Some(Claim::rax_of_the_last_call());
    }
    // System V returns `struct { double a; long b; }` in XMM0 and RAX. A
    // number the function computed and also used is in XMM0 at every return
    // of such a function, as it may be at those of one that returns the
    // integer alone; only the callers tell.
    let beside = function.sysv_float_returns
        && integer_proof
        && !shows_float
        && !answer.is_some_and(|answer| answer.unread() && !answer.float_handed_on)
        && xmm0.is_some_and(|xmm0| number_beside_rax(function, xmm0));
    if beside && !unrendered && matches!(double, Double::No | Double::Argument) {
        double = Double::Value;
    }
    let unsure = shows_float && function.float_result.is_some_and(|settled| settled.unsure);
    if unsure && matches!(double, Double::No | Double::Argument) {
        double = Double::Value;
    }
    if !unrendered
        && !shared
        && pair.is_none()
        && ((integer_proof && !shows_float && !beside) || (certain && !shows_integer && !contended))
    {
        return Some(Claim::proven());
    }
    // RAX holding a value the IR does not model at a return (a register
    // a call clobbered, copied there) is no `void`: the text shows none.
    let hidden = !shown && rax_unknown(function);
    if !unrendered && !shown && !hidden && pair.is_none() && double == Double::No {
        return Some(Claim::proven());
    }
    // What the callers say, every way in being known.
    let answer = answer.filter(|answer| {
        // A jump to the entry must be the function's own.
        answer
            .jumps
            .iter()
            .all(|jump| function.insns.iter().any(|insn| insn.address == *jump))
    });
    // XMM0 handed to the next function called as its argument (`g(f(x))`):
    // the function's result, where the function does not leave the register
    // as it was (`UnreadResult::float_passed`).
    let passed = match answer {
        Some(answer)
            if matches!(double, Double::Value | Double::CallLeft(_))
                && xmm0.is_none_or(|xmm0| !keeps(function, xmm0)) =>
        {
            answer.float_passed.len()
        }
        _ => 0,
    };
    let unread = answer.is_some_and(|answer| {
        answer.unread()
            && passed == 0
            // A caller returning with XMM0 as the function left it would
            // hand on a double the function wrote there.
            && !(answer.float_handed_on && super::return_uses::writes_float_result(ir))
    });
    let nothing_else = super::return_uses::ResultReads::default();
    let reads = answer
        .and_then(|answer| answer.reads.as_ref())
        .or((passed != 0).then_some(&nothing_else));
    // A caller that reads XMM0 first and RAX after it. Where the function
    // leaves XMM0 as it was, a compiler that sees that (`-fipa-ra`) reads the
    // caller's own value there; where it changes XMM0, the read is of the
    // result.
    let own_xmm0 = shown
        && reads.is_some_and(|reads| {
            use super::return_uses::ResultPair::{RaxRdx, RaxXmm0};
            reads.integer.is_empty() && reads.registers & RaxRdx.bits() & RaxXmm0.bits() != 0
        })
        && xmm0.is_some_and(|xmm0| keeps(function, xmm0));
    if own_xmm0 {
        double = Double::No;
    }
    // `void` is inferred only where nothing says RAX holds a result: no
    // caller reads RAX after the call, and no instruction writes RAX for a
    // return alone (`return_uses::writes_dedicated_result`), which a
    // compiler removes from a function that returns nothing. Either one,
    // with the text showing no value in RAX (a value some path leaves in
    // RAX and another does not, or one the IR does not model), leaves the
    // type unknown, not guessed.
    let rax_set = super::return_uses::writes_dedicated_result(ir);
    // The result is, or may be, in XMM0 and a second register: callers that
    // read XMM0 alone take one part of it (`f(x).a`). So do those of
    // `struct { float x, y; }`, whole in XMM0.
    let two = pair.is_some_and(|pair| pair != super::return_uses::ResultPair::RaxRdx.name())
        || function.sysv_float_returns
            && answer.is_none_or(|answer| answer.float_width.bits() != Some(64))
            && super::return_uses::returns_64_bits_loaded(ir)
        || xmm0.is_some_and(|xmm0| {
            function.blocks.iter().any(|block| {
                matches!(&block.term, Terminator::Return { values, target: None, .. }
                if values.iter().any(|&(loc, value)| {
                    loc == RetLoc::Vector(xmm0) && super::emit::two_halves(function, value)
                }))
            })
        });
    let (status, ty, callers) = if unread {
        let registers = if shown { "RAX, RDX or XMM0" } else { "XMM0" };
        // The loader ignores what the functions of its lifecycle arrays
        // leave, but code may reach one through a reference the scan does
        // not see (a table of 32-bit offsets).
        let callers = match answer {
            Some(answer) if answer.lifecycle_only => format!(
                "called only by the loader from its {} as far as the image shows",
                answer.lifecycle_arrays.join(" and ")
            ),
            _ => format!("no caller reads {registers}"),
        };
        if rax_set {
            (ReturnTypeStatus::Unknown, None, callers)
        } else {
            (ReturnTypeStatus::Inferred, Some("void"), callers)
        }
    } else if let Some(reads) = reads {
        let (int_read, float_read) = (
            !reads.integer.is_empty(),
            !reads.float.is_empty() || (passed != 0 && reads.integer.is_empty()),
        );
        match (int_read, float_read) {
            // XMM1 or ST0 alone read after a call: some result, not this
            // text's.
            (false, false) if !reads.beside.is_empty() => {
                (ReturnTypeStatus::Unknown, None, String::new())
            }
            (false, true) if two => (
                ReturnTypeStatus::Unknown,
                None,
                float_sites(reads.float.len(), passed),
            ),
            // RAX shows nothing: only XMM0 may be the result, and no
            // caller reads it or hands it on.
            (false, false) if !shown && !rax_set && reads.handed_on.is_empty() => (
                ReturnTypeStatus::Inferred,
                Some("void"),
                "no caller reads XMM0".to_owned(),
            ),
            (true, _) if !shown => (
                ReturnTypeStatus::Unknown,
                None,
                sites(reads.integer.len(), "RAX"),
            ),
            (true, _) if reads.rdx_alone() => (
                ReturnTypeStatus::Unknown,
                None,
                sites(reads.integer.len(), "RDX"),
            ),
            (true, false) if shown => (
                ReturnTypeStatus::Inferred,
                Some("integer"),
                sites(reads.integer.len(), "RAX"),
            ),
            (false, true) if own_xmm0 => (
                ReturnTypeStatus::Inferred,
                Some("integer"),
                "a call site reads RAX, and the function leaves XMM0 as it was".to_owned(),
            ),
            (false, true) if double != Double::No => {
                let callers = float_sites(reads.float.len(), passed);
                let width = answer.and_then(|answer| answer.float_width.bits());
                let own = (convention)
                    .and_then(|convention| callees.float_results(ir.entry, convention))
                    .and_then(|results| results.lane);
                let number = match own {
                    // The function's own instructions leave a `float` at
                    // every return.
                    Some(32) => (width != Some(64) && !callees.xmm0_vector_read(ir.entry, 32))
                        .then_some("float"),
                    Some(_) => Some("double"),
                    None => number_type(function, width, shows_float),
                };
                match number {
                    Some(number) => (ReturnTypeStatus::Inferred, Some(number), callers),
                    None => (ReturnTypeStatus::Unknown, None, callers),
                }
            }
            _ => (ReturnTypeStatus::Unknown, None, String::new()),
        }
    } else {
        (ReturnTypeStatus::Unknown, None, String::new())
    };
    // An `int (*)(void)` whose text shows no value: the C runtime reads EAX
    // as the code leaves it, which the callers' answer leaves out.
    let callers = match (
        &registered,
        answer.and_then(|answer| answer.registered.as_ref()),
    ) {
        (Some((RegisteredAs::Int, _)), Some(registration)) if !shown => {
            let reads = format!("the C runtime reads EAX ({})", registration.with.join(", "));
            if callers.is_empty() {
                reads
            } else {
                format!("{callers}; {reads}")
            }
        }
        _ => callers,
    };
    let allows = match &double {
        Double::No if unrendered && ty.is_none() => {
            "a floating-point result the text does not show".to_owned()
        }
        Double::No if shared && ty.is_none() => {
            "RAX as code another function may start at leaves it".to_owned()
        }
        // Returns that hand on a call's result
        // (`Function::forwarded_returns`) return what the call leaves: RAX,
        // or a double in XMM0.
        Double::No if shown && ty.is_none() && !function.forwarded_returns.is_empty() => {
            "RAX or XMM0 as the call whose result it returns leaves them".to_owned()
        }
        // RAX shows a value no write sets for the return alone: a result,
        // or one left there (a load, a copy the function also used).
        Double::No if shown && ty.is_none() => "RAX, or void".to_owned(),
        Double::No if hidden && ty.is_none() => {
            "RAX holds a value the text does not show".to_owned()
        }
        Double::No if rax_set && !shown && ty.is_none() => {
            "RAX, written for a return on some path".to_owned()
        }
        Double::No => String::new(),
        Double::Argument if !shown => match ty {
            Some("double" | "float") => "its first double argument unchanged".to_owned(),
            Some(_) => "or its first double argument unchanged".to_owned(),
            None => "void, or its first double argument unchanged".to_owned(),
        },
        Double::Argument => "RAX, or its first double argument unchanged".to_owned(),
        Double::CallLeft(evidence) => evidence.clone(),
        // The text shows XMM0 alone.
        Double::Value if shows_float && ty.is_none() && rax_of_a_call(function) => {
            let second = match function.float_result {
                Some(settled) if settled.second.xmm1 => ", XMM1 a second one",
                _ => "",
            };
            format!("XMM0 may hold a double result, or RAX that of a call{second}")
        }
        Double::Value => match bits_in_both(function) {
            Some(size) if shows_integer && !shows_float => {
                let register = if size == 4 { "EAX" } else { "RAX" };
                format!("XMM0 may hold a double result{BITS_IN_BOTH}{register}")
            }
            _ => {
                let second = function.float_result.map(|settled| settled.second);
                let second = match second.map(|second| (second.rax, second.xmm1)) {
                    Some((true, true)) => ", RAX or XMM1 a second one",
                    Some((true, false)) => ", RAX a second one",
                    Some((false, true)) => ", XMM1 a second one",
                    _ => "",
                };
                format!("XMM0 may hold a double result{second}")
            }
        },
    };
    let allows = match ty {
        Some("float") => allows.replace("double", "float"),
        _ => allows,
    };
    let allows = match pair {
        Some(pair) if allows.is_empty() => format!("{pair} {PAIR_EVIDENCE}"),
        Some(pair) => format!("{pair} {PAIR_EVIDENCE}; {allows}"),
        None => allows,
    };
    let evidence = match (allows.is_empty(), callers.is_empty()) {
        (false, false) => format!("{allows}; {callers}"),
        (false, true) => allows,
        (true, _) => callers,
    };
    // Nothing decides, but RAX looks like no result: the readable view may
    // guess `void`. No such guess where the text holds RAX over calls that
    // return in XMM0: a compiler does that with a result too. None either
    // where a caller reads RDX.
    let evidence = if microsoft
        && status == ReturnTypeStatus::Unknown
        && shown
        && !shows_float
        && !unrendered
        && !function.joined_scalars
        && !function.rax_kept
        && !reads.is_some_and(|reads| reads.rdx_alone())
        && super::left_over::rax_left_over(function, ir, table, callees)
    {
        format!("{evidence}; {}", super::left_over::EVIDENCE)
    } else {
        evidence
    };
    let stored = ReturnType {
        status,
        ty: ty.map(str::to_owned),
        evidence: evidence.clone(),
    };
    // Where XMM0 may hold a double the text does not show, or the callers
    // say `void` of a value the text shows, the text claims no type and
    // says why. A type the callers infer from RAX alone the text already
    // shows as what it is (`uint64_t`, the convention's register); one
    // left unknown is marked under the return-types layer
    // (`Claim::marked_if_unknown`).
    if double == Double::No && !unread && !hidden && !(rax_set && !shown) && pair.is_none() {
        return Some(Claim {
            stored,
            line: None,
            mark: false,
            floats: false,
        });
    }
    let line = match (status, ty) {
        (ReturnTypeStatus::Inferred, Some(ty)) => {
            format!("// return type: inferred {ty} ({evidence})")
        }
        _ => format!("// return type: unknown ({evidence})"),
    };
    Some(Claim {
        stored,
        line: Some(line),
        mark: true,
        floats: pair.is_some()
            || contended_float
            || unsure
            || (status == ReturnTypeStatus::Inferred && ty == Some("void")),
    })
}

/// Whether the function also stores `value`, a value it hands back in
/// RAX, or what it was copied, extended or narrowed from (through joins):
/// `this->x = v;` leaves `v` in RAX where `return this->x = v;` does, and
/// MSVC leaves such a copy in a function that returns nothing. Asked only
/// under Microsoft x64.
fn stored_too(function: &Function, value: ValueId) -> bool {
    let mut seen: Vec<ValueId> = Vec::new();
    let mut work = vec![value];
    while let Some(id) = work.pop() {
        if seen.contains(&id) || seen.len() >= 64 {
            continue;
        }
        seen.push(id);
        match &function.value(id).op {
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            Op::Ext { v, .. } | Op::Extract { lo: 0, v } => work.push(*v),
            _ => {}
        }
    }
    function.blocks.iter().any(|block| {
        block.body.iter().any(|&id| match &function.value(id).op {
            Op::Store { v, .. } => {
                seen.contains(v)
                    || matches!(&function.value(*v).op,
                        Op::Ext { v: from, .. } | Op::Extract { lo: 0, v: from }
                            if seen.contains(from))
            }
            _ => false,
        })
    })
}

/// Whether RAX reaches some return as a value the IR does not model
/// (through joins): a register a call clobbered, moved to RAX, may be the
/// result.
fn rax_unknown(function: &Function) -> bool {
    function.blocks.iter().any(|block| match &block.term {
        Terminator::Return {
            values,
            target: None,
            ..
        } => values.iter().any(|&(loc, value)| {
            let RetLoc::Integer(var) = loc else {
                return false;
            };
            let mut seen: Vec<ValueId> = Vec::new();
            let mut work = vec![value];
            while let Some(id) = work.pop() {
                if seen.contains(&id) || seen.len() >= 64 {
                    continue;
                }
                seen.push(id);
                match &function.value(id).op {
                    Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
                    Op::Unknown { var: source, .. } if *source != var => return true,
                    _ => {}
                }
            }
            false
        }),
        _ => false,
    })
}

/// Whether some return hands back in RAX a value the function also stores
/// ([`stored_too`]).
fn returns_a_stored_value(function: &Function) -> bool {
    function.blocks.iter().any(|block| match &block.term {
        Terminator::Return {
            values,
            target: None,
            ..
        } => values
            .iter()
            .any(|&(loc, value)| matches!(loc, RetLoc::Integer(_)) && stored_too(function, value)),
        _ => false,
    })
}

/// "1 call site reads RAX", "3 call sites read XMM0".
fn sites(count: usize, register: &str) -> String {
    if count == 1 {
        format!("1 call site reads {register}")
    } else {
        format!("{count} call sites read {register}")
    }
}

/// `double` for a number in XMM0 whose width the function's own instructions
/// do not settle (`float_results`): the evidence says so for a
/// number of either width, and the text may show a `float`. `None` where the
/// numbers the returns show are of two widths or the callers read another
/// one (`callers`), and where the text shows none (`shows_float`) and the
/// callers read 32 bits, which may be half of a `double`, or copy the
/// register.
fn number_type(
    function: &Function,
    callers: Option<u16>,
    shows_float: bool,
) -> Option<&'static str> {
    let mut shown = None;
    if shows_float {
        for block in &function.blocks {
            let Terminator::Return {
                values,
                target: None,
                ..
            } = &block.term
            else {
                continue;
            };
            let Some(value) = super::emit::float_returned(function, values) else {
                continue;
            };
            let Some((_, lane)) = super::emit::shown_float_lane(function, value) else {
                continue;
            };
            if lane == super::calls::FloatLane::Register {
                continue;
            }
            if shown.is_some_and(|bits| bits != lane.bits()) {
                return None;
            }
            shown = Some(lane.bits());
        }
    }
    let known = match (shown, callers) {
        (Some(shown), Some(callers)) => shown == callers,
        (Some(_), None) | (None, Some(64)) => true,
        (None, _) => shows_float,
    };
    known.then_some("double")
}

/// The call sites that read XMM0, and those that hand it to the next
/// function called.
fn float_sites(read: usize, passed: usize) -> String {
    let passed = match passed {
        0 => None,
        1 => Some("1 call site passes XMM0 on as an argument".to_owned()),
        count => Some(format!("{count} call sites pass XMM0 on as an argument")),
    };
    match (read, passed) {
        (0, Some(passed)) => passed,
        (_, None) => sites(read, "XMM0"),
        (_, Some(passed)) => format!("{}, {passed}", sites(read, "XMM0")),
    }
}

/// The variable of the register named `name`.
fn register(function: &Function, name: &str) -> Option<VarId> {
    function
        .vars
        .iter()
        .position(
            |var| matches!(&var.variable, crate::ssa::Variable::Register { root } if root == name),
        )
        .and_then(|position| VarId::try_from(position).ok())
}

/// Whether some path brings to a return the value register `var` (XMM0)
/// had at the entry, which no instruction reads: the function's first
/// floating-point argument, returned unchanged, or nothing.
fn received(function: &Function, var: VarId, value: ValueId) -> bool {
    let mut seen: Vec<ValueId> = Vec::new();
    let mut work = vec![value];
    while let Some(id) = work.pop() {
        if seen.contains(&id) || seen.len() >= 64 {
            continue;
        }
        seen.push(id);
        match &function.value(id).op {
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            Op::LiveIn(same)
                if *same == var && !super::calls::read_by_an_instruction(function, id) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Whether register `var` (XMM0) holds at every return what it held at the
/// entry.
fn keeps(function: &Function, var: VarId) -> bool {
    function.blocks.iter().all(|block| match &block.term {
        Terminator::Return {
            values,
            target: None,
            ..
        } => (values.iter())
            .find(|&&(loc, _)| loc == RetLoc::Vector(var))
            .is_none_or(
                |&(_, value)| matches!(function.value(value).op, Op::LiveIn(same) if same == var),
            ),
        Terminator::TailCall { .. } => false,
        _ => true,
    })
}

/// System V: whether XMM0 may reach a return as it was at the entry, in a
/// function that never names it: on some path from the entry to a return,
/// every call is to a callee shown to keep XMM0. Past the bound, yes.
fn entry_xmm0_returned(function: &Function, callees: &dyn CalleeSource) -> bool {
    const BOUND: usize = 256;
    let keeps = |call: ValueId| match &function.value(call).op {
        Op::Call(site) => match site.target {
            super::hir::Target::Direct { address } => callees
                .float_results(address, CallConvention::SysvAmd64)
                .is_some_and(|results| (results.kept & !results.written) & 1 != 0),
            super::hir::Target::Indirect { .. } => false,
        },
        _ => true,
    };
    let mut work: Vec<usize> = function
        .blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| matches!(block.term, Terminator::Return { target: None, .. }))
        .map(|(index, _)| index)
        .collect();
    let mut seen = vec![false; function.blocks.len()];
    let mut steps = 0;
    while let Some(index) = work.pop() {
        if std::mem::replace(&mut seen[index], true) {
            continue;
        }
        steps += 1;
        if steps > BOUND {
            return true;
        }
        let block = &function.blocks[index];
        let cut = block
            .body
            .iter()
            .any(|&id| matches!(function.value(id).op, Op::Call(_)) && !keeps(id));
        if cut {
            continue;
        }
        if block.preds.is_empty() || block.idom as usize == index {
            return true;
        }
        work.extend(block.preds.iter().map(|&pred| pred as usize));
    }
    false
}

/// Whether an instruction reads the entry value of the register `name`.
fn reads_register(function: &Function, name: &str) -> bool {
    let Some(var) = register(function, name) else {
        return false;
    };
    (0..function.values.len() as ValueId).any(|id| {
        function.value(id).op == Op::LiveIn(var)
            && super::calls::read_by_an_instruction(function, id)
    })
}

/// Whether RAX holds at some return what a call returned there, itself or
/// through joins.
fn rax_of_a_call(function: &Function) -> bool {
    let mut work: Vec<ValueId> = (function.blocks.iter())
        .filter_map(|block| match &block.term {
            Terminator::Return {
                values,
                target: None,
                ..
            } => values
                .iter()
                .find(|(loc, _)| matches!(loc, RetLoc::Integer(_)))
                .map(|&(_, value)| value),
            _ => None,
        })
        .collect();
    let mut seen = HashSet::new();
    while let Some(id) = work.pop() {
        if !seen.insert(id) {
            continue;
        }
        match &function.value(id).op {
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            Op::CallResult { .. } => return true,
            _ => {}
        }
    }
    false
}
