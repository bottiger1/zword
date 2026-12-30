# What a call leaves in the floating-point result registers

`proofs.exe` is a stripped x86-64 PE built from the hand-written
`proofs_pe.s`, and `proofs.so` a stripped x86-64 ELF shared object built
from `proofs_elf.s`, both by `build.sh` (zig 0.17.1, LLD). `more.so` comes
from the hand-written `more_elf.s`, `returns.so` and `forwards.so` from the
hand-written `returns_elf.s` and `forwards_elf.s`, `pads.so` from `pads_elf.s` (the
assembly g++ 11.4 gives for the C++ in its header), `chains.so` from
`chains_elf.s` (the assembly gcc 11.4 gives for the C in its header, and
some hand-written code), `pops.so` from `pops_elf.s` (what clang 20.1
gives), `mixed.so` from `mixed_elf.s` (gcc 11.4), `kept.so` from `kept_elf.s`
(gcc 13.3), `split.so` from the hand-written `split_elf.s`, `guards.so` from
`guards_elf.s` (the same, with
the stack protector on), `probe.exe` from `probe_pe.s` with an import
library `build.sh` makes from `probe_ntdll.def`, and `slots.exe` from
`slots_pe.s` with that library and one from `slots_other.def`, and
`wfloat.dll` from `wfloat_pe.s` and `wfloat_ext_pe.s` (what clang 20.1
gives for the C in their headers, MinGW target). The builds are
reproducible:

| File | Bytes | SHA-256 |
| --- | --- | --- |
| `proofs.exe` | 3,072 | `1fa2d2cf2a853b785bf5faee36bd8d2cd478ec197f585b09b53453f531963f42` |
| `proofs.so` | 3,168 | `c2405e5ac7098b3b93fb97b03998c40eeddb6234f4cc2d1bd9b868c236cbf3aa` |
| `more.so` | 3,064 | `a9bd06de1807446bfc3a7b1eaed406afff46680e5c8df64bee336ebfbffc4f64` |
| `returns.so` | 4,008 | `95c26d4ee59112264f5bb111b6f6f78a87838eb4a928981b2843d947104af55f` |
| `forwards.so` | 3,056 | `afb60d19aaae7bf0fa5a0e73db21f0be58b26695daf2dc6e52bee5f04e63c008` |
| `pads.so` | 3,200 | `8447d496226cdd6402762f3442aa16e665c7cd141e6ab24d62f83b0d168b9adc` |
| `probe.exe` | 2,048 | `e966c5cada54197cf5206931ffe1ff5e5fece04e856d0d6933c53455c252a181` |
| `chains.so` | 6,168 | `3171a21addaef89fa763acd889fbb46207379d7edf7c1b94021db08a709f54be` |
| `mixed.so` | 2,848 | `5e8357d026a60749bf25d819354ddec504243919422d3df431826763d7393b74` |
| `kept.so` | 5,056 | `91d062da9d59ba2fe9b83805c63ebc21565bb9ea70b978732ffd6d55f988d1f5` |
| `split.so` | 2,088 | `e86e4cd2ba9bc34738f412d37f853de0a0023480ed24537ca3ec9761881081a3` |
| `pops.so` | 2,456 | `30ee0bd7f87c902c440890f75048e40aedf34e43112576755c02d57d4614ee7f` |
| `guards.so` | 4,024 | `c49642a0c4fc2a7835fd1998c13bdc5bd00c57e4a73c5cad064f63e87d867d76` |
| `slots.exe` | 2,048 | `ecc47e6f46c456a4df47c219c3b712fb9f719b4be9711191d0d3319d4cfd2f9e` |
| `wfloat.dll` | 3,072 | `a38ebca90cbc950fe425d6476f5acd060be290e340785b6d5ffd2b26239a5d1d` |

None of them is ever run.

A compiler that sees a local callee's code may keep its own value in a
call-clobbered register across a call that does not write it: GCC's
`-fipa-ra` (on at `-O1` and above, for ELF and MinGW targets) and every
caller of MSVC's stack probe `__chkstk`, which keeps all registers but R10
and R11. After such a call the register holds the caller's value, so a
call's XMM0 (XMM1 under System V) is the caller's own value only where
the callee does not use the register at all (writes it nowhere, and calls
only functions that do not either), and its result where it writes it
anywhere: a compiler keeps a value there across a call only in the first
case.

`proofs.exe` (Microsoft x64):

| Function | What reaches the call |
| --- | --- |
| `big` `0x140001100` | its parameter `d` in XMM0, across the probe at `0x140001040` |
| `keep_d` `0x140001130` | its parameter `d` in XMM0, across `count`, which writes only EAX |
| `handed` `0x140001160` | the result of `get`, which writes XMM0 |
| `via_pointer` `0x140001180` | what a callee through a pointer left in XMM0 |
| `via_import` `0x1400011a0` | what the import `GetTickCount`, called through its stub, left in XMM0 |
| `unproven` `0x1400011c0` | the result of `maybe`, which writes XMM0 on one path and leaves it on the other |
| `pass_on` `0x140001200` | its second parameter, a double in XMM1, in the same position of `mix` |
| `both_made` `0x140001230` | (no call) a value made in EAX and one loaded into XMM0, both only for the return |
| `mixed_return` `0x140001240` | (no call) a double constant on one path, a stored double on the other |
| `kept_return` `0x140001280` | a double in XMM0 that `keeper` reads, writes EAX and leaves in XMM0, which still holds it at the return |
| `held_return` `0x1400012a0` | a double in XMM0 that `count` neither reads nor writes, which still holds it at the return |
| `unrecorded` `0x140001320` | its parameter `d` in XMM0, across `wrapper`, which calls `count`; neither uses XMM0 |
| `made_after` `0x140001360` | the result of `maker`, which calls `count` and then writes XMM0 |
| `conv_after` `0x140001390` | the result of `conv`, which writes XMM0 with `cvtdq2ps` (an instruction lifted in part) |
| `opaque_after` `0x1400013c0` | not known: `restore` runs FXRSTOR, which may write XMM0 or not |

`user` reads what `kept_return` and `held_return` leave in RAX and in XMM0,
so that neither is taken to return nothing.

`proofs.so` (System V):

| Function | What reaches the call |
| --- | --- |
| `keep_b` `0x15c0` | the result of `get` in XMM0 and the parameter `b` in XMM1 |
| `keep_d` `0x15e0` | the parameter `d` in XMM0, across `count` |
| `handed` `0x1600` | the result of `get` |
| `via_pointer` `0x1620` | what a callee through a pointer left |
| `via_import` `0x1640` | what the import `ext` left |
| `unproven` `0x1660` | the result of `maybe`, which writes XMM0 on one path and leaves it on the other |
| `handed_only` `0x1680` | the result of `get`, the fixed double parameter of the variadic `vlog`, which saves XMM1 to XMM7 when AL is not zero |
| `to_vsum` `0x16a0` | nothing: the variadic `vsum` reads XMM0 only in its register save area, and AL is zero |
| `join_narrow` `0x16c0` | a float on both paths, read by `use_double` as a double |
| `join_float` `0x16e0` | a float on both paths, read by `use_float` as a float |

The whole code of a callee counts, not only its ordinary returns.
`more.so` (System V; its functions are exported by these names):

| Function | What reaches the call |
| --- | --- |
| `k_thunk` | the result of `dispatch_thunk`, which jumps through a retpoline thunk (`call; pause; lfence; jmp; mov [rsp], rax; ret`) to a callee through a pointer |
| `k_inline` | the result of `dispatch_inline`, the same thunk inline |
| `k_push` | the result of `dispatch_push`, which jumps through `push rdi; ret` |
| `k_store_next` | the parameter `d`: `store_next` stores next to its return address, not over it |
| `k_three` | not shown: `comb3` reads XMM2, which `-fipa-ra` keeps across `get`; partial |
| `k_two` | the result of `get` and the parameter `b`; `comb2` reads only XMM0 and XMM1 |
| `k_unknown_ret` | (its return) what `opaque` left in RAX or in XMM0 after FXRSTOR: `opaque` may keep XMM0, which then holds what the function received: partial |
| `k_made_ret` | (its return) EAX made for the return |

The thunk's own return (`0x161c`) and `dispatch_push` (`0x16a0`) are
partial: their returns go where the function sent them.

`pads.so` (System V, `-fnon-call-exceptions`): `k_pad` hands `use_d` the
result of `guarded`, whose landing pad loads 2.0 into XMM0 and continues
to the return; `k_plain` hands it the parameter `d`, across `plain`, which
has no landing pad.

`probe.exe` (Microsoft x64): `big` `0x140001010` hands `scale` its
parameter `d` in XMM0, across `__chkstk` imported from ntdll.dll through a
stub: the probe keeps every register but R10 and R11 wherever it is linked
from. `big_slot` `0x140001040` does the same calling the probe through its
import slot.

`returns.so` (System V; the `k_` functions are exported by these names):

| Function | What reaches the call or the return |
| --- | --- |
| `k_alias` | the result of `get`: `r_alias` stores get's address over its return address through a copy of RSP |
| `k_earlier` | the result of `get`: `r_earlier` stores it in an earlier block than its returns |
| `k_below` | the result of `get`: `r_below` stores it below RSP, then moves RSP onto it |
| `k_home`, `k_red` | the parameter `d`: `n_home` and `n_red` store into the caller's home space and the red zone, next to the return address |
| `k_int_ret`, `k_int_tail` | (the return) what `i1` makes in EAX, after a call or in tail position: `i1` adds to what `i2` returns, a chain past the depth limit, so nothing says what it leaves in XMM0, which it may keep: after a call partial, in tail position (where the source returns i1's result) `auto` |
| `k_opaque_int` | (the return) EAX, which `opaque_int` makes after FXRSTOR, which may write XMM0 or keep it: partial |
| `k_dbl_ret`, `k_dbl_tail` | (the return) what `w1` hands on from a chain past the depth limit whose last function writes only XMM0: nothing says what w1 leaves in XMM0, which it may keep: after a call partial, in tail position `auto` |
| `k_opaque_tail` | (the return) what `opaque` leaves in RAX or XMM0 after FXRSTOR, in tail position: `auto` |
| `k_ptr_ret` | (the return) what a callee through a pointer leaves: `auto` |

`forwards.so` (System V; the `k_` functions are exported by these names;
`i1`, `w1` and `opaque` are copies of those of `returns.so`):

| Function | What reaches the return |
| --- | --- |
| `k_ptr_tail` | a tail jump through a pointer: `auto` |
| `k_two` | tail jumps to `w1` and to `opaque`: `auto` |
| `k_int_dbl` | tail jumps to `i1` and to `w1`: `auto` |
| `k_dbl_rdx`, `k_ptr_rdx` | what `w1` or a callee through a pointer leaves, with EDX cleared after the call: not the whole result; partial for `w1`; for the pointer RAX:RDX (`zw_rax_rdx`), EDX written for the return |
| `k_ptr_kept` | what a callee through a pointer leaves in RAX, also stored from RAX: the callee returns an integer; `uint64_t` |
| `k_mixed` | what `w1` leaves on one path, 5 on the other; partial |

`r_alias` (`0x18d0`), `r_earlier` (`0x18e0`) and `r_below` (`0x1900`) are
partial: their returns go where the function sent them.

`chains.so` (System V; the `k_` and `t_` functions are exported by these
names). `-fipa-ra` keeps a double in XMM0 across a local callee that uses
no XMM register:

| Function | What reaches the return or the call |
| --- | --- |
| `k_h1_tail`, `k_h3` | (the return) what `h1` or `h3` leaves: the double of a chain past the depth limit, kept across `note`, which writes EAX: `auto` |
| `k_h1`, `k_h_after`, `k_i1` | (the return, after a call) what `h1`, `h_after` or `i1` leaves, which nothing says anything of XMM0 about: partial |
| `k_made` | (the return) what `made_kept` leaves: a double it made, kept across `count`: `auto` |
| `k_i3_tail` | (the return) what `i3` leaves: EAX made within the limit, with XMM0 as the caller's: `uint64_t` |
| `t_direct` | (the tail call to `sink`) the parameter `d` in XMM0, which `sink` reads: the tail call shows it |
| `t_after_keeper`, `k_drap`, `k_vla` | (the tail call to `sink`, after a call that keeps XMM0) the parameter `d` in XMM0, which `sink` reads: the tail call shows it |
| `t_after_keeper_nontail`, `k_vla2` | (the call to `sink`) the parameter `d`, shown |
| `k_keep2` | (the call to `r_use`) the parameter `d`, kept across `r_count`, which returns through the return thunk (`call L; pause; lfence; jmp; L: lea rsp, [rsp + 8]; ret`); (the jump to the thunk, its return) its own double, which the thunk keeps: partial |
| `k_skip` | (the call to `sink`) what `skip_caller` leaves: `skip` returns one frame up with nothing stored there, and no trap follows the call: unknown, partial |
| `k_own_thunk` | (its return) through a return thunk of its own: partial |

`slots.exe` (Microsoft x64; `d` in XMM0 reaches `scale` across a local
callee):

| Function | The callee |
| --- | --- |
| `k_probe_slot` `0x1400010a0` | calls `__chkstk` through its import slot and moves RSP by RAX: `d` |
| `k_slot_only` `0x140001100` | calls `__chkstk` through its import slot and returns: `d` |
| `k_slot_fixed` `0x140001120` | calls `__chkstk` through its import slot and moves RSP by a constant: `d` |
| `k_probe_jmp` `0x1400010c0` | jumps to `__chkstk` through its import slot: unknown, partial |
| `k_other_slot` `0x1400010e0`, `k_other_jmp` `0x140001140` | calls or jumps to `Tick` through its import slot: the convention's, what the callee leaves |

`guards.so` (System V; the `k_` functions are exported by these names).
Each has a local array, so the stack protector checks its guard before
the function returns, which leaves RAX set:

| Function | What reaches the return |
| --- | --- |
| `k_arr`, `k_arr_ext` | in XMM0 what `w1` (a chain past the depth limit) or the import `ext_d` left, in RAX what the check computed: either may be the result; partial |
| `k_int_arr` | in RAX `note`'s result times 3, made for the return; `lfill` and `note` use no XMM register: `uint64_t` |
| `k_int_arr_ext` | in RAX `ext_i`'s result times 3, made for the return, which is the result: `uint64_t` |

`pops.so` (System V, clang; exported by name): `k_pop` keeps the stack
aligned with `push rax` / `pop rax`, so RAX at the return is what the pop
loads, and XMM0 what the import `g` left: either may be the result,
partial. `k_pop2` is the same with a `sub rsp` frame.

`mixed.so` (System V, gcc; exported by name):

| Function | What reaches the return |
| --- | --- |
| `mix_entry`, `mix_made` | one exit hands on `ia`, which keeps XMM0 (so XMM0 holds the function's own double there), the other tail-calls `db`, a double: no forwarding. `mix_made` is partial; `mix_entry` returns the double it received or what `db` computes, marked |
| `after_call`, `after_call2` | a constant double written after the call: `/*double*/` |
| `ld_after` | an x87 result after the call: partial |

`kept.so` (System V, gcc; exported by name). `i1` and `l1` are int chains
past the depth limit (`l1` reads its double argument) and `rd` runs
`rdrand`: nothing says what any does with XMM0, and GCC keeps a double
there across them.

| Function | What reaches the return |
| --- | --- |
| `h_deep`, `h_rdrand` | RAX from `i1` or `rd`, XMM0 the double `dg` returned if they keep it: partial, not `auto` |
| `v_write`, `v_through`, `v_entry` | the same after `i1`, with XMM0 a double the function wrote, one `dg` returned kept across `ia`, or the one it received: partial |
| `mix_ptr`, `mix_two` | one exit hands on `ia`, which keeps XMM0, the other a call through a pointer or a double callee: partial |
| `r_keep`, `r_keep2` | after a call to `l1`, which reads the double, the double itself: partial |
| `wrap_call`, `wrap_read_call`, `r_fwd` | a tail jump to `dd1` (a double chain past the limit), to `rx` or to `l1`: `auto`; the tail call of `r_fwd` shows the double it received |

`split.so` (System V; exported by name), in the shape GCC's SLP
vectorizer gives two adjacent pointer stores: one `movups` of the pair
joined in XMM0 (`movq`, `movq`, `punpcklqdq`).

| Function | What reaches the return |
| --- | --- |
| `node_init` | XMM0 the joined pair, kept across `bump`, which writes no XMM register; the text shows the store as two 8-byte stores, but the store read the pair: no double made for the return, return type unknown |
| `node_scale` | the same store, then its double argument squared into XMM0: a double, proven |

`wfloat.dll` (Microsoft x64, clang; exported by name). The builder observes
XMM0 at a Microsoft x64 return only where it holds a value the function
wrote and nothing it shows read; elsewhere the text shows what RAX holds.

| Function | What reaches the return |
| --- | --- |
| `w_keep` | RAX and XMM0 as `imp_d`, a double function, left them: return type unknown |
| `w_fwd` | a tail jump to `imp_d`: return type unknown |
| `w_same` | RAX the address of `G`, XMM0 the float argument (RCX is not read): return type unknown |
| `w_left` | the same, and its one caller `w_user` reads neither register: inferred `void` |
| `w_user` | XMM0 as `w_left` left it: return type unknown |
| `w_zero_or`, `w_pos` | 0.0f written for the return, or what `ext_f` returns: a float, proven |
| `w_int`, `w_store` | `1`, nothing; XMM0 as it entered, with RCX read (no float argument): proven |
| `w_void` | RAX as `ext_i` left it, XMM0 as it entered (`ext_i` keeps it, RCX is read): an integer or nothing, not proven |
