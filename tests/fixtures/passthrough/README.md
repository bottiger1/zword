# passthrough

`ifn.so` (x86-64 ELF shared object) is built by `build.sh` from `ifn.c` with
GCC (`gcc -O2 -g -shared -fPIC`). Its callers reach the indirect function
`q_ifn` through the PLT: nothing gives the call a prototype, and the second
argument reaches the callee in `rsi` untouched. The file is never run.

| Function | Code |
|---|---|
| `p_ifn` | `q_ifn(b, k) + 1`: `rdi` narrowed, `rsi` handed on as received |
| `p_ifn_cmp` | `q_ifn(x > 5, k) + 1`: `rdi` computed, `rsi` handed on as received |

`stub` (x86-64 ELF executable, static, no C library) is built by `build.sh`
from `stub.c` with GCC. Its callers reach the indirect function `q_irel`
through an IPLT entry (an `IRELATIVE` slot that no symbol names) and a
trampoline `tramp` that jumps through a function pointer: both are code of
the image whose destination is not known, and the second argument reaches
it in `rsi` untouched. The file is never run.

| Function | Code |
|---|---|
| `p_iplt` | `q_irel(a + 1, k) + 1` through the IPLT entry |
| `p_tramp` | `tramp(a + 1) + 1`, `rsi` handed on as received |

`tramp.so` (x86-64 ELF shared object) is built by `build.sh` from `tramp.c`
with GCC. `p_plt_tramp` calls the trampoline `tramp`, which jumps through a
function pointer, through the PLT: the slot binds to the trampoline, and
the second argument reaches the destination in `rsi` untouched.
