# handon

Callers that hand an argument register on untouched, built by `build.sh`
(GCC for the ELF images, zig cc for `pe.dll`). The files are never run.

| Image | Built with |
|---|---|
| `direct` | `gcc -O2 -no-pie -fno-pie -fcf-protection=none` from `direct.c` |
| `wrap.so` | `gcc -O2 -shared -fPIC -fcf-protection=none` from `wrap.c` |
| `wrap_noplt.so` | the same with `-fno-plt` |
| `wrap_retp.so` | the same with `-mindirect-branch=thunk` |
| `pe.dll` | `zig cc -target x86_64-windows-gnu -O2 -shared -nostdlib` from `pe.c` |

| Function | Code |
|---|---|
| `c_direct` | `F(a + 1, k) + 1`: the second argument handed on in `rsi` (`rdx`) to a function of the image that reads it |
| `c_set` | `F(a + 1, a) + 1`: both arguments set |
| `c_loc` | through `g_loc`, a direct jump to that function |
| `c_ext` | through `g_ext`, a jump to an import's PLT entry (`-fno-plt`: through its GOT slot) |
| `c_f3` | through `g_f3`, a jump to an exported function's PLT entry (`-fno-plt`: through its GOT slot) |
| `c_up` | through `g_up`, a jump through a pointer variable (`-mindirect-branch=thunk`: through a retpoline) |

Review probes: `probes.S` (as `probes.so`): `e2` pushes RSI and hands the
slot's address to `g_ptr2`, which reads RSI through it, so the push is no
save; `k_13` reads RDI and RDX, `k_2` only RSI. `gap.c` (as `gap.so`, gcc
-O2): `hG(a, b, c)` reads `a` and `c`; `c2` hands RSI and RDX on.

Round 2: `e4` pushes RDX and RSI and passes the lower slot's address, so
the callee reads both; its callers take RSI and RDX. `e5` passes a
scratch slot below the pushed RDX: RSI is a marked gap, RDX is read.

Round 3: `e6` pushes RSI and hands out the CFA (entry RSP + 8); the callee
reads the save below it. `e7` and `e8` put a pad (`sub rsp, 8`) or a
pushed immediate between two pushes; `e9` overwrites a save; `e10` stores
RSP to memory; `e11` passes it by `lea`. Each caller takes every register
the callee reads through the pointer.

Round 4: `e12` pushes a computed value between two saves, `e13` writes the
pad with the call's result after the call, and `e14` stores EDI into the
pad. Any frame address a function lets go of reaches every save, so each
caller passes RDX.

Round 5: `e15` copies RSP through RAX into RDI, `e16` passes the slot below
the save, `e17` pushes RSI as its callee's stack argument (`g7` reads
`[rsp + 8]`), and `e18` tests the flags of `sub rsp, 8`. Each caller passes
RSI.
