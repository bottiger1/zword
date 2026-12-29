//! Results of a call in registers after the first.
//!
//! The builder names what a call leaves in its convention's integer return
//! register as the call's result, and leaves every other register the
//! convention does not preserve unknown. Some conventions return a result
//! in more than one register:
//!
//! - System V AMD64: an integer result of two eightbytes in RAX and RDX
//!   (System V AMD64 psABI, "Returning of Values": the next available
//!   register of the sequence %rax, %rdx).
//! - AAPCS64: a result is returned in the registers that would pass it as
//!   the first argument (AAPCS64, "Result Return"), so a composite of up to
//!   16 bytes in X0 and X1; Swift's convention (swiftcc) returns up to four
//!   words in X0 to X3.
//! - Go's register ABI (`ABIInternal`, Go 1.17 and later): results are
//!   assigned to the integer argument registers in order (X0 to X15 on
//!   arm64; RAX, RBX, RCX, RDI, RSI, R8 to R11 on amd64).
//!
//! The Microsoft x64 convention returns integers in RAX alone.
//!
//! A register of that list that the function reads after the call, before
//! anything else writes it, holds what the callee returned there: the
//! convention defines it as a result exactly as it defines the first one.
//! Such a read is named as a result of the call, printed after the call as
//! `__result_<register>()`, with the same assumption about the callee that
//! the call's convention already is.
//!
//! A direct callee that calls nothing and whose code the analysis read
//! completely (see `crate::callee_effects`) defines every register it
//! writes on its way to a return; the graph lists those. A read of one of
//! them after a call to it is the callee's output and is named the same
//! way. Any other register the call leaves unknown stays unknown.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::calls::{CalleeSource, ObjcArcRegister};
use super::hir::{Function, Op, RetLoc, Target, Terminator, ValueId, VarId};
use super::origin::{Basis, InsnIx};
use super::pipeline::GraphSideInfo;
use crate::callee_effects::LeavesResult;
use crate::ir::{BinaryOp, CallConvention};

/// The integer registers after the first in which `convention` returns
/// results, in order.
///
/// The floating-point and vector return registers count too: a result of
/// class SSE is returned in XMM0 and XMM1 (System V psABI, "Returning of
/// Values", an x87 one in ST0), a floating-point one in XMM0 (Microsoft x64, "Return
/// values"), a floating-point or HFA/HVA result in V0 to V3 (AAPCS64,
/// "Result Return"), and Go's register ABI assigns floating-point results
/// to X0-X14 on amd64 and F0-F15 on arm64.
pub fn extra_result_registers(convention: CallConvention) -> &'static [&'static str] {
    match convention {
        // System V returns a `long double` in ST0 (a complex one in ST0
        // and ST1).
        CallConvention::SysvAmd64 => &["rdx", "xmm0", "xmm1", "st0", "st1"],
        CallConvention::MicrosoftX64 => &["xmm0"],
        // i386: a 64-bit result in EDX:EAX.
        CallConvention::I386(_) => &["edx"],
        CallConvention::Aapcs64 => &["x1", "x2", "x3", "v0", "v1", "v2", "v3"],
        // RISC-V psABI: a 2xXLEN scalar returns in a0 and a1, a
        // floating-point one in fa0 (and fa1 for a pair).
        CallConvention::RiscvLp64 => &["a1", "fa0", "fa1"],
        // PowerPC: a two-register integer result in r3 and r4, a
        // floating-point one in f1 (and f2 for a pair on 64-bit).
        CallConvention::Ppc64ElfV2 | CallConvention::Ppc64ElfV1 => &["ppc_r4", "ppc_f1", "ppc_f2"],
        CallConvention::Ppc32Sysv => &["ppc32_r4", "ppc_f1"],
        // SPARC: a two-word integer result in %o0 and %o1 (V8); V9 returns
        // small aggregates in %o0-%o3.
        CallConvention::Sparc32 => &["sparc32_o1"],
        CallConvention::Sparc64 => &["sparc_o1"],
        // avr-gcc: a 32-bit result in r22-r25.
        CallConvention::AvrGcc => &["avr_w22"],
        // Xtensa: a two-word result in the next register.
        CallConvention::XtensaCall0 | CallConvention::XtensaWindowed => &["xt_a3"],
        CallConvention::XtensaCall4 => &["xt_a7"],
        CallConvention::XtensaCall8 => &["xt_a11"],
        CallConvention::XtensaCall12 => &["xt_a15"],
        // MIPS: a two-register integer result in $v0 and $v1, a
        // floating-point one in $f0 (and $f2 for a pair on N32/N64).
        CallConvention::Mips32O32 | CallConvention::Mips32O32Be => &["mips32_r3", "mips32_f0"],
        CallConvention::MipsN32
        | CallConvention::MipsN32Be
        | CallConvention::MipsN64
        | CallConvention::MipsN64Be => &["mips64_r3", "mips64_f0", "mips64_f2"],
        CallConvention::GoInternalArm64 => &[
            "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13",
            "x14", "x15", "v0", "v1", "v2", "v3", "v4", "v5", "v6", "v7", "v8", "v9", "v10", "v11",
            "v12", "v13", "v14", "v15",
        ],
        CallConvention::GoInternalAmd64 => &[
            "rbx", "rcx", "rdi", "rsi", "r8", "r9", "r10", "r11", "xmm0", "xmm1", "xmm2", "xmm3",
            "xmm4", "xmm5", "xmm6", "xmm7", "xmm8", "xmm9", "xmm10", "xmm11", "xmm12", "xmm13",
            "xmm14",
        ],
        _ => &[],
    }
}

/// Name every read of a further result register after a call as that
/// call's result. Returns how many unknowns became results.
pub fn name_extra_results(function: &mut Function, side: Option<&GraphSideInfo>) -> u32 {
    name_extra_results_with_objc_arc(function, side, &BTreeMap::new(), None)
}

/// [`name_extra_results`]. With `callees`, a later call's candidate
/// argument that the callee's own reads show it takes
/// (`calls::callee_takes_float`) reads the result handed on to it.
pub(super) fn name_extra_results_with_objc_arc(
    function: &mut Function,
    side: Option<&GraphSideInfo>,
    objc_arc_calls: &BTreeMap<u64, ObjcArcRegister>,
    callees: Option<&dyn CalleeSource>,
) -> u32 {
    let outputs: &[(u64, Vec<String>)] = side.map_or(&[], |side| &side.callee_outputs);
    // By call instruction: the call, its block and the registers it
    // returns results in after the first.
    let mut calls: HashMap<InsnIx, (ValueId, usize, Vec<&str>)> = HashMap::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for &id in &block.body {
            let value = function.value(id);
            let Op::Call(site) = &value.op else {
                continue;
            };
            let Some(convention) = site.convention else {
                continue;
            };
            let [instruction] = function.origins.members(value.origin) else {
                continue;
            };
            if site.darwin_stack_check(function).is_some()
                || function
                    .insns
                    .get(*instruction as usize)
                    .is_some_and(|insn| objc_arc_calls.contains_key(&insn.address))
            {
                continue;
            }
            let mut registers: Vec<&str> = extra_result_registers(convention).to_vec();
            if let Target::Direct { address } = site.target
                && let Some((_, written)) = outputs.iter().find(|(callee, _)| *callee == address)
            {
                registers.extend(written.iter().map(String::as_str));
            }
            if registers.is_empty() {
                continue;
            }
            calls.insert(*instruction, (id, index, registers));
        }
    }
    if calls.is_empty() {
        return 0;
    }
    let read = really_read(function, callees, true);
    // Without what a return hands on: a register nothing else reads there may
    // be left over.
    let used = really_read(function, callees, false);
    let mut asked = HashMap::new();
    let mut named = Vec::new();
    for (id, value) in function.values.iter().enumerate() {
        let Op::Unknown { var, cause } = value.op else {
            continue;
        };
        // An unknown that stands for several causes is not one call's. One
        // that only a later call's candidate argument list holds is not
        // read by the function's code: the list ends at it.
        if !read[id] || function.origins.members(value.origin) != [cause] {
            continue;
        }
        let Some((call, block, registers)) = calls.get(&cause) else {
            continue;
        };
        let whole = function
            .vars
            .get(usize::from(var))
            .is_some_and(|info| info.bits == value.bits && info.class == value.class);
        let root = function.var_name(var);
        let result = registers.contains(&root.as_str())
            && callee_writes(function, *call, &root, callees, &mut asked);
        if whole && result {
            named.push((id as ValueId, *call, *block, var));
        }
    }
    one_value_a_result(function, &mut named);
    let mut count = 0;
    // The callees that leave a scalar in XMM0, asked once each.
    let mut scalars: BTreeSet<u64> = BTreeSet::new();
    for &(_, call, _, var) in &named {
        if let Op::Call(site) = &function.value(call).op
            && let Target::Direct { address } = site.target
            && function.var_name(var) == "xmm0"
            && let Some(callees) = callees
            && asked.get(&address).is_some_and(|written| written & 1 != 0)
            && scalars.insert(address)
        {
            for bits in [32, 64] {
                if !callees.xmm0_vector_read(address, bits) {
                    function.scalar_results.push((address, bits));
                }
            }
        }
    }
    // Microsoft x64 returns one value: what a function that returns a scalar
    // in XMM0 leaves in RAX is none. That it does, an instruction says that
    // uses the scalar.
    let scalar_calls: BTreeSet<ValueId> = named
        .iter()
        .filter(|&&(id, call, _, var)| {
            used[id as usize]
                && matches!(&function.value(call).op, Op::Call(site)
                if site.convention == Some(CallConvention::MicrosoftX64)
                    && matches!(site.target, Target::Direct { address }
                        if function.scalar_results.iter().any(|&(of, _)| of == address)))
                && function.var_name(var) == "xmm0"
        })
        .map(|&(_, call, _, _)| call)
        .collect();
    for (id, call, block, var) in named {
        count += u32::from(make_result(function, block, call, id, var));
    }
    forget_integer_results(function, &scalar_calls);
    join_unknowns(function);
    if count > 0 {
        function.recount();
    }
    count
}

/// Make each join of nothing but what calls left in XMM0, none of it named a
/// result (`Builder::joined_float_results`), the one unknown it is.
fn join_unknowns(function: &mut Function) {
    let phis: Vec<ValueId> = (function.blocks.iter())
        .flat_map(|block| block.phis.iter().copied())
        .collect();
    let xmm0 = |function: &Function, id: ValueId| match &function.value(id).op {
        Op::Unknown { var, .. } => function.var_name(*var) == "xmm0",
        _ => false,
    };
    let mut only: BTreeSet<ValueId> = phis.iter().copied().collect();
    loop {
        let before = only.len();
        let kept = only.iter().copied().filter(|&phi| {
            matches!(&function.value(phi).op, Op::Phi { inputs, .. }
                if inputs.iter().all(|&(_, input)| only.contains(&input) || xmm0(function, input)))
        });
        only = kept.collect();
        if only.len() == before {
            break;
        }
    }
    let mut made = Vec::new();
    for &phi in &only {
        let mut seen = BTreeSet::from([phi]);
        let mut work = vec![phi];
        let (mut of, mut causes) = (None, BTreeSet::new());
        while let Some(id) = work.pop() {
            match &function.value(id).op {
                Op::Phi { inputs, .. } => work.extend(
                    (inputs.iter().map(|&(_, input)| input)).filter(|&input| seen.insert(input)),
                ),
                Op::Unknown { var, .. } => {
                    of = Some(*var);
                    causes.extend(function.origins.members(function.value(id).origin).iter());
                }
                _ => {}
            }
        }
        if let (Some(var), Some(&cause)) = (of, causes.first()) {
            made.push((phi, var, cause, causes));
        }
    }
    for (phi, var, cause, causes) in made {
        let mut origin = function.origins.single(cause);
        for &other in &causes {
            let single = function.origins.single(other);
            origin = function.origins.union(origin, single);
        }
        let value = &mut function.values[phi as usize];
        value.op = Op::Unknown { var, cause };
        value.origin = origin;
        value.basis = Basis::Unknown;
        for block in &mut function.blocks {
            block.phis.retain(|&id| id != phi);
        }
    }
}

/// Leave one value of `named` for each register of each call, read wherever
/// another stood for the same one (a join of what the call left, with
/// itself).
fn one_value_a_result(function: &mut Function, named: &mut Vec<(ValueId, ValueId, usize, VarId)>) {
    let mut first: HashMap<(ValueId, VarId), ValueId> = HashMap::new();
    let mut same: HashMap<ValueId, ValueId> = HashMap::new();
    named.retain(|&(id, call, _, var)| match first.get(&(call, var)) {
        Some(&earlier) => {
            same.insert(id, earlier);
            false
        }
        None => {
            first.insert((call, var), id);
            true
        }
    });
    if same.is_empty() {
        return;
    }
    let map = |id: ValueId| same.get(&id).copied().unwrap_or(id);
    for value in &mut function.values {
        value.op.map_operands(map);
    }
    for block in &mut function.blocks {
        block.term.map_operands(map);
    }
}

/// Make the integer result of each of `calls` that nothing but the
/// function's returns reads what it is, a register the call clobbered. One
/// that something else reads is kept: the code says it is a result.
fn forget_integer_results(function: &mut Function, calls: &BTreeSet<ValueId>) {
    for id in 0..function.values.len() as ValueId {
        let Op::CallResult {
            call,
            loc: RetLoc::Integer(var),
        } = function.value(id).op
        else {
            continue;
        };
        if !calls.contains(&call) || !only_returned(function, id) {
            continue;
        }
        let Some(&cause) = function
            .origins
            .members(function.value(call).origin)
            .first()
        else {
            continue;
        };
        if function.var_name(var) == "rax"
            && let Some(insn) = function.insns.get(cause as usize)
        {
            let address = insn.address;
            let joined = joins_other_calls(function, call);
            function.forgotten_results.push((address, joined));
        }
        let value = &mut function.values[id as usize];
        value.op = Op::Unknown { var, cause };
        value.basis = Basis::Unknown;
    }
}

/// The calls of functions that never write RAX after which a text misreads
/// it, and what the text holds of the value before them.
#[derive(Debug, Clone, Default)]
pub(super) struct RaxMisread {
    /// The addresses of the calls.
    pub calls: BTreeSet<u64>,
    /// The text returns nothing: the results of the calls were left out as
    /// none.
    pub nothing: bool,
    /// One of those calls' scalars joins those of other calls.
    pub joined: bool,
    /// What RAX holds at every return, an instruction of the function made.
    pub made: bool,
    /// RAX holds at some return what the function was entered with, or the
    /// stack pointer, which a prologue copies there: no result.
    pub unset: bool,
}

/// The calls of functions that never write RAX (`kept`) from which the text
/// would take RAX all the same, beside what other paths leave there, or whose
/// result in RAX was left out as none ([`forget_integer_results`]) and left
/// the function without one. Such a function may return what RAX held before
/// them.
pub(super) fn rax_misread(
    function: &Function,
    returns_nothing: bool,
    kept: &BTreeMap<u64, LeavesResult>,
) -> RaxMisread {
    let mut found = RaxMisread {
        nothing: returns_nothing,
        ..RaxMisread::default()
    };
    let callee = |call: ValueId| match &function.value(call).op {
        Op::Call(site) => match site.target {
            Target::Direct { address } => {
                matches!(kept.get(&address), Some(result) if *result != LeavesResult::Nothing)
            }
            _ => false,
        },
        _ => false,
    };
    let address = |call: ValueId| {
        let [instruction] = function.origins.members(function.value(call).origin) else {
            return None;
        };
        (function.insns.get(*instruction as usize)).map(|insn| insn.address)
    };
    if returns_nothing {
        for (id, value) in function.values.iter().enumerate() {
            if matches!(value.op, Op::Call(_))
                && callee(id as ValueId)
                && let Some(address) = address(id as ValueId)
                && let Some(&(_, joined)) =
                    (function.forgotten_results.iter()).find(|&&(call, _)| call == address)
            {
                found.calls.insert(address);
                found.joined |= joined;
            }
        }
        return found;
    }
    // What RAX holds at the returns, all of one type.
    let mut work: Vec<ValueId> = Vec::new();
    for block in &function.blocks {
        if let Terminator::Return { values, .. } = &block.term {
            work.extend(values.iter().filter_map(|&(loc, value)| {
                matches!(loc, RetLoc::Integer(var) if function.var_name(var) == "rax")
                    .then_some(value)
            }));
        }
    }
    let (mut calls, mut others, mut results) = (Vec::new(), false, false);
    let mut seen = BTreeSet::new();
    while let Some(id) = work.pop() {
        if !seen.insert(id) {
            continue;
        }
        match &function.value(id).op {
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            Op::Ext { v, .. } | Op::Extract { v, .. } => work.push(*v),
            Op::CallResult { call, .. } if callee(*call) => calls.push(*call),
            Op::CallResult { .. } => results = true,
            // Not set on some path: no result. Another register the function
            // was entered with may be: `return p;`.
            Op::LiveIn(var) if matches!(function.var_name(*var).as_str(), "rax" | "rsp") => {
                found.unset = true;
                return found;
            }
            Op::Unknown { .. } => return found,
            _ => others = true,
        }
    }
    found.made = calls.is_empty() && !results;
    if others || results {
        found.calls.extend(calls.into_iter().filter_map(address));
    }
    found
}

/// Whether what `call` left in XMM0 is read where paths join it with what
/// other calls left there.
fn joins_other_calls(function: &Function, call: ValueId) -> bool {
    let result = |id: ValueId| match function.value(id).op {
        Op::CallResult {
            call,
            loc: RetLoc::Live(_),
        } => Some(call),
        _ => None,
    };
    function.values.iter().any(|value| match &value.op {
        Op::Phi { inputs, .. } => {
            inputs.iter().any(|&(_, input)| result(input) == Some(call))
                && (inputs.iter())
                    .all(|&(_, input)| result(input).is_some() || is_phi(function, input))
        }
        _ => false,
    })
}

fn is_phi(function: &Function, id: ValueId) -> bool {
    matches!(function.value(id).op, Op::Phi { .. })
}

/// The calls whose result in XMM0 something but a return reads.
pub(super) fn read_scalars(function: &Function) -> BTreeSet<ValueId> {
    let mut calls = BTreeSet::new();
    for (id, value) in function.values.iter().enumerate() {
        if let Op::CallResult {
            call,
            loc: RetLoc::Live(var),
        } = value.op
            && function.var_name(var) == "xmm0"
            && !only_returned(function, id as ValueId)
        {
            calls.insert(call);
        }
    }
    calls
}

/// Whether a return shows XMM0 (and XMM1) alone, taking what RAX holds for a leftover
/// (`emit::returned_at`), in a function that reads what different calls left
/// in XMM0 after they join. That the calls returned numbers says nothing about
/// what the function returns, and a value it set in RAX may be the result.
pub(super) fn rax_beside_joined_scalars(function: &Function) -> bool {
    if function.float_result.is_some() || !joins_scalars(function) {
        return false;
    }
    let pair = (function.result_pair)
        .is_some_and(|proof| proof.pair == super::return_uses::ResultPair::Xmm0Xmm1);
    function.blocks.iter().any(|block| {
        let Terminator::Return { values, .. } = &block.term else {
            return false;
        };
        let vector = pair
            || matches!(
                super::emit::returned_at(function, values),
                Some((RetLoc::Vector(_), _))
            );
        vector
            && values.iter().any(|&(loc, value)| {
                matches!(loc, RetLoc::Integer(var) if function.var_name(var) == "rax")
                    && !matches!(function.value(value).op, Op::LiveIn(_) | Op::Unknown { .. })
            })
    })
}

/// Whether something but a return reads the join of what different calls left
/// in XMM0.
fn joins_scalars(function: &Function) -> bool {
    let left = |id: ValueId| match function.value(id).op {
        Op::CallResult {
            call,
            loc: RetLoc::Live(var),
        } if function.var_name(var) == "xmm0" => Some(call),
        _ => None,
    };
    (function.values.iter().enumerate()).any(|(id, value)| {
        let Op::Phi { inputs, .. } = &value.op else {
            return false;
        };
        let calls: Option<BTreeSet<ValueId>> =
            inputs.iter().map(|&(_, input)| left(input)).collect();
        calls.is_some_and(|calls| calls.len() > 1) && !only_returned(function, id as ValueId)
    })
}

/// Whether only returns read `id`, itself or through joins.
fn only_returned(function: &Function, id: ValueId) -> bool {
    let mut joined = vec![id];
    let mut at = 0;
    while let Some(&read) = joined.get(at) {
        at += 1;
        for (reader, value) in function.values.iter().enumerate() {
            let mut reads = false;
            value
                .op
                .for_each_operand(|operand| reads |= operand == read);
            if !reads {
                continue;
            }
            if !matches!(value.op, Op::Phi { .. }) {
                return false;
            }
            if !joined.contains(&(reader as ValueId)) {
                joined.push(reader as ValueId);
            }
        }
    }
    function.blocks.iter().all(|block| {
        let mut reads = false;
        block
            .term
            .for_each_operand(|operand| reads |= joined.contains(&operand));
        !reads || matches!(block.term, Terminator::Return { .. })
    })
}

/// Whether the callee of `call` leaves its own value in `root` after it
/// returns. A direct call's XMM0 and XMM1 hold its result only where its
/// code writes them on every path that returns
/// (`CalleeSource::float_results`): a compiler that sees that a callee
/// leaves a register alone may keep its own value there across the call
/// (GCC's `-fipa-ra`, the stack probe `__chkstk`). A call through a
/// pointer, and any other register, leaves the convention's.
fn callee_writes(
    function: &Function,
    call: ValueId,
    root: &str,
    callees: Option<&dyn CalleeSource>,
    asked: &mut HashMap<u64, u8>,
) -> bool {
    let bit = match root {
        "xmm0" => 1,
        "xmm1" => 2,
        _ => return true,
    };
    let Op::Call(site) = &function.value(call).op else {
        return true;
    };
    let (Target::Direct { address }, Some(convention), Some(callees)) =
        (site.target, site.convention, callees)
    else {
        return true;
    };
    if !matches!(
        convention,
        CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
    ) {
        return true;
    }
    let written = *asked.entry(address).or_insert_with(|| {
        callees
            .float_results(address, convention)
            .map_or(0, |results| results.written)
    });
    written & bit != 0
}

/// Whether `value` is what a call or an instruction the IR does not model
/// left in another register than `var`, on every path or on some, and on
/// none what one left in `var` itself.
fn moved_unknown(function: &Function, value: ValueId, var: VarId) -> bool {
    let mut seen = vec![value];
    let mut at = 0;
    let mut moved = false;
    while let Some(&id) = seen.get(at) {
        at += 1;
        if at > 64 {
            return false;
        }
        match &function.value(id).op {
            Op::Unknown { var: of, .. } if *of == var => return false,
            Op::Unknown { .. } => moved = true,
            Op::Phi { inputs, .. } => {
                for &(_, input) in inputs {
                    if !seen.contains(&input) {
                        seen.push(input);
                    }
                }
            }
            _ => {}
        }
    }
    moved
}

/// Which values something other than a call's candidate argument list
/// reads, directly or through phis. A candidate argument in an XMM
/// register that the callee takes (`calls::callee_takes_float`, asked of
/// `callees`), or that the function moved there from another register, is
/// read. Without `returns`, what only a return hands on is not, and neither
/// is what an instruction names and does not use: a register it clears
/// (`xorps xmm0, xmm0`), or one it writes the low lane of.
fn really_read(
    function: &Function,
    callees: Option<&dyn CalleeSource>,
    returns: bool,
) -> Vec<bool> {
    let count = function.values.len();
    let mut read = vec![false; count];
    // Phi inputs, propagated below.
    let mut phi_inputs: Vec<(ValueId, ValueId)> = Vec::new();
    let mark = |operand: ValueId, read: &mut Vec<bool>| {
        if let Some(slot) = read.get_mut(operand as usize) {
            *slot = true;
        }
    };
    // A candidate argument in an XMM register that the callee takes, or
    // that the function moved there from another register.
    let mark_float_arguments = |site: &super::hir::CallSite, read: &mut Vec<bool>| {
        for arg in &site.args {
            let super::hir::ArgLoc::Register(var) = arg.loc;
            if !function.var_name(var).starts_with("xmm") {
                continue;
            }
            // What an earlier call left in another register,
            // moved into this one for the call: the function
            // handed it on.
            let moved = site.convention == Some(CallConvention::MicrosoftX64)
                && arg.written
                && moved_unknown(function, arg.value, var);
            if (moved
                || callees.is_some_and(|callees| {
                    super::calls::callee_takes_float(function, site, var, callees)
                }))
                && let Some(slot) = read.get_mut(arg.value as usize)
            {
                *slot = true;
            }
        }
    };
    for (id, value) in function.values.iter().enumerate() {
        match &value.op {
            Op::Phi { inputs, .. } => {
                phi_inputs.extend(inputs.iter().map(|&(_, input)| (id as ValueId, input)));
            }
            Op::Call(site) => {
                if let Target::Indirect { value } = site.target {
                    mark(value, &mut read);
                }
                mark(site.mem, &mut read);
                mark_float_arguments(site, &mut read);
            }
            Op::Bin(BinaryOp::Xor | BinaryOp::Subtract, a, b) if !returns && a == b => {}
            Op::Insert { v, .. } if !returns => mark(*v, &mut read),
            op => op.for_each_operand(|operand| mark(operand, &mut read)),
        }
    }
    for block in &function.blocks {
        match &block.term {
            Terminator::TailCall { site, values } => {
                if let Target::Indirect { value } = site.target {
                    mark(value, &mut read);
                }
                mark_float_arguments(site, &mut read);
                for &(_, value) in values.iter().filter(|_| returns) {
                    mark(value, &mut read);
                }
            }
            Terminator::Return { .. } if !returns => {}
            term => term.for_each_operand(|operand| mark(operand, &mut read)),
        }
    }
    // A phi something reads reads its inputs.
    let mut changed = true;
    while changed {
        changed = false;
        for &(phi, input) in &phi_inputs {
            if read[phi as usize] && !read[input as usize] {
                read[input as usize] = true;
                changed = true;
            }
        }
    }
    read
}

/// Turn the unknown `id` of register `var` into a result of `call` in
/// `block`, placed after the call and its other results.
fn make_result(
    function: &mut Function,
    block: usize,
    call: ValueId,
    id: ValueId,
    var: VarId,
) -> bool {
    let body = &mut function.blocks[block].body;
    let Some(mut at) = body.iter().position(|&value| value == call) else {
        return false;
    };
    at += 1;
    while at < body.len()
        && matches!(&function.values[body[at] as usize].op,
            Op::CallResult { call: of, .. } | Op::Result { of, .. } if *of == call)
    {
        at += 1;
    }
    body.insert(at, id);
    let value = &mut function.values[id as usize];
    value.op = Op::CallResult {
        call,
        // A result after the first: the call's own value is the result
        // in its convention's return register.
        loc: RetLoc::Live(var),
    };
    value.basis = Basis::Assumed;
    true
}

#[cfg(test)]
#[path = "call_results_tests.rs"]
mod tests;
