# return_type_proofs

Functions whose return type the code does not decide, each compiled from a
source whose declared type another source with the same code contradicts,
built by `build.sh` (gcc 11.4, clang 20, MSVC cl 14.50, mingw-w64 GCC 10,
one of them assembled;
`keepw2_mingw.dll` is stripped). They are never run. None of them may get a
proven return type, except the counter-cases at the end.

| File | Function | Code | Why the type is open |
|---|---|---|---|
| `vol_gcc.so`, `vol_clang.so`, `vol.dll` | `v_touch`, `v_touch64`, `v_ack`, `a_touch`, `i_touch` | `mov eax, [rdi]; ret` (a store first in `v_ack`) | a volatile or atomic read whose value nothing uses leaves the load in RAX; `int i_touch` is the same code (MSVC folds it with `v_touch`) |
| `rd_gcc.so` | `r_rdrand`, `r_rdrand_i` | `rdrand eax; ret` | the instruction is not modeled: the text is partial |
| | `r_rdtsc`, `r_xchg` | `rdtsc`, `xchg` | an instruction kept for its effect writes RAX |
| `keep_gcc.so` | `k_strtod` | `call strtod; ...; call bump; ret` | `strtod` returns a double, which `bump` keeps in XMM0 |
| `keepw2_mingw.dll` | `w_atof` | the same with the `atof` import | |
| `proto_gcc.so` | `d_strtod`, `f_strtof` | `call strtod; store; ret` | the prototype's double is in XMM0; RAX holds nothing it returns |
| `flt.dll` | `p_strtod`, `p_atof` | the same under the Microsoft x64 convention | |
| `arg_gcc.so` | `a_id`, `a_bump`, `a_store`, `a_fid` | `ret`, `add [g], 1; ret`, ... | `double f(double a) { return a; }` is `ret`, as `void f(void)` is |
| | `a_bump_got` | a pointer left in RAX, the argument in XMM0 | |
| `jmp.dll` | `vi` | `inc [counter]; jmp geti` | `geti`, a static leaf with no unwind entry below `vi`, sets RAX for its own return |
| `noret_gcc.so` | `n_int`, `n_dbl`, `n_void` | `exit` or `abort` on every path | a function that never returns has the same code whatever it declares |
| `stored.dll` | `inherit` | `mov eax, ecx; mov [rbx+0xc8], ecx; ret` on one path | MSVC leaves a copy of the value it stores in EAX; `return self->place = v;` is the same code |
| | `heard` | a call's float result plus a time, stored, left in XMM0 | the same under XMM0 |
| `wrap.dll` | 0x180001000 | `jmp [__imp_puts]` | a `void` wrapper that tail-calls `puts` is the import stub's jump, which takes the import's name and prototype |
| `leaf.dll` | `install` | a store, then a jump to a leaf at a 4-byte boundary after `int3` (MSVC `/O1`), with no unwind entry | the leaf sets RAX for its own return |
| `adjacent.dll` | `vi` | two stores, then `jmp` to the very next address, where the linker placed the leaf `zz_geti` (no `int3` between) | the leaf sets RAX for its own return |
| `tail.dll` | `vc`, `vd` | `cmp; mov; jg zz_geti; ret`, and stores then `jmp zz_getj` to the very next address | the unnamed leaves, past each function's own code and entered only by its jump, set RAX for their own returns |
| `hidden_elf.so` (assembled) | `make` | `mov rcx, rdi; ...; call blend; mov rax, rcx; ret` | a result returned in memory, its pointer kept in RCX across a leaf the IR does not summarize: the text shows no value, yet RAX holds one |
| `buy.dll` (cl `/EHsc /MD /LD`) | 0x180001000 (`bn_buy`) | `call bn_alloc; mov rdx, rax; test rax, rax; jne L; call bn_fail; nop; L: ...; mov rax, rdx; ret` | the failure path runs on with RDX as `bn_fail` left it (only the caller's `__assume(0)` says it does not return), so the text shows no value; yet RAX is written for the return, and both inserts read it: never `void` |

Counter-cases, proven: `k_comp` in `keep_gcc.so` (a double computed for
the return and kept across `tick`), `l_half` in `flt.dll` (the same under
the Microsoft x64 convention) and the constructor `Base::Base` at
0x180001000 in `ctor.dll`, which ends in `mov rax, rcx` (MSVC constructors
return `this`, and its placement-new caller `make_in_place` returns that
pointer). `plus1` and `twice` in `stored.dll` (values computed for the
return alone) and `say_twice` in `wrap.dll` (the import's prototype, for a
function with returns of its own) are proven too, and so are `poke` and `keep` in `stored_sysv_gcc.so` (gcc 13.3; `*p = v; return v;` is `mov [rdi], esi; mov eax, esi; ret`: GCC and clang leave no copy in EAX of a function that returns nothing, as MSVC does). In `inf_gcc.so` the callers decide: `inc` is inferred integer
and `hd` inferred double.
In `pair_gcc.so` (gcc 13.3), `r_div` (RDX written by `cqo` and `idiv`) and
`r_d` (XMM1 stored) return one register and are proven; `r_l` (`*o = d * 2.0;
return a + 1;`) is unknown, as gcc compiles `double s = d * 2.0; *o = s;
return (struct dl){ s, a + 1 };` (`struct dl { double d; long l; }`, in XMM0
and RAX) to the same bytes; `r_ll`
(`lea rax, ...; lea rdx, ...; ret`) and `r_dd` (`mulsd xmm1; addsd xmm0;
ret`) are proven two-register results (`struct { long a, b; }` in RAX:RDX,
`struct { double x, y; }` in XMM0:XMM1): both registers are written for
every return. So are, in `pair2_gcc.so` (gcc 13.3,
`-fno-semantic-interposition`), `v_add` and `v_scale` (`struct { float x,
y, z; }` in XMM0:XMM1) and `r_ld` (`struct { long a; double b; }` in RAX
and XMM0). `w_some` writes RDX for one return and hands on `mk`'s pair at
the other; its caller `use_some` reads RAX and RDX after the call, which
proves the pair; `w_none`, the same code under a caller that reads RAX
alone, stays unknown.
`pair3_O0_gcc.so`, `pair3_O2_gcc.so` and `pair3_hard_gcc.so` (gcc 13.3,
`-O0`, `-O2`, and `-O1 -fzero-call-used-regs=used-gpr`) hold results whose
text must give both registers right. `r_i128` (`imul rsi; add rax, 1; adc
rdx, 0`) reads the low half of the product in both registers: its
assignment stays before the return. `r_fff` packs two floats in XMM0
(`unpcklps`), shown as the whole register. At -O0, `r_il` and `r_fff`
store their members one by one and load the structure whole, which the
text keeps in variables of other widths: they stay unknown, and so does
`x_ffl` (`{float, float, long}`: an 8-byte load over two 4-byte stores
makes XMM0): a declined pair is never a proven one-register result. So
does `pr_mulhi`, whose `xor edx, edx` before the return clears the high
half of the shifted product (a cleared register proves no result). Under
`-fzero-call-used-regs`, `v_copy` and `v_store` clear RAX with every other
register they used before the return, which proves nothing; `z_hi`
(`{a * 3, 0}`), `z_widen` (`(unsigned __int128)a`) and `s_div` clear RDX
the same way, which a pair with a zero member and a scalar both give:
they stay unknown.

`crt.dll` (cl `/MD /LD`) and `crt_mt.exe` (cl `/MT`) are built from
`crt.c`, whose functions the C runtime calls from `.CRT$XCU` (`_initterm`),
`.CRT$XIU` (`_initterm_e`), `atexit` and `_onexit`. Proven by registration:
`xc_void`, `reg`, `ax_void` (`void (*)(void)`), `xi_load` and `ox_load`
(`int (*)(void)`); the debug directory's POGO section list and the load
configuration's volatile metadata hold their addresses only to describe
the image. `xc_int`, an `int` function cast into the `void` table, keeps
the result its code computes, and `xc_called`, also called directly, is
inferred from its callers. Addresses are in `tests/onecall.rs`.

`zr.c` (gcc 13.3 -O1; `zr_plain`, `zr_hard` with `-fzero-call-used-regs=used-gpr`,
`zr_mixed` with the attribute on `i_fwd` and `i_arg` alone): `i_fwd` returns
what a call through a pointer left in XMM0, which built to clear the
registers it used is `call rax; ...; xor eax, eax; ret`, the code of a
function returning 0 after the call. In `zr_hard` the image clears
registers that never hold a result before its returns (`h_sum`, `h_sum2`):
`i_fwd` is unknown. `i_arg` also clears RDI: unknown in both images that
clear. In `zr_mixed` only `i_arg` does, so the image is not taken as
hardened and `i_fwd` is proven, stating the assumption. `r_zero` sets 0
before its epilogue (`mov eax, 0; add rsp, 8; ret`): proven everywhere.

`zravx.c` (gcc 13.3 -O1 -mavx -fzero-call-used-regs=used): every function
that clears a register that never holds a result ends the run with VEX
`vxorps`, which the scan steps over as a clear: `i_fwd` is unknown.
