# passthrough

`ifn.so` (x86-64 ELF shared object) is built by `build.sh` from `ifn.c` with
GCC (`gcc -O2 -g -shared -fPIC`). Its callers reach the indirect function
`q_ifn` through the PLT: nothing gives the call a prototype, and the second
argument reaches the callee in `rsi` untouched. The file is never run.

| Function | Code |
|---|---|
| `p_ifn` | `q_ifn(b, k) + 1`: `rdi` narrowed, `rsi` handed on as received |
| `p_ifn_cmp` | `q_ifn(x > 5, k) + 1`: `rdi` computed, `rsi` handed on as received |
