# Microsoft x64 variadic functions

`va.c`, built by `build.sh` as `va.dll` (zig cc, x86_64-windows-gnu, -O2 without vectorizing or unrolling).
`v_sum(n, ...)` and `v_buf(out, n, ...)` spill the registers past their
fixed parameters to the home space and take va_start's pointer there;
their callers pass only the arguments they set. `fixed_addr` hands the
address of its fourth parameter's home slot to `peek`: that slot is a
parameter, read.

Review probes: `probes.S` (as `probes.dll`). `mv_ref` and `mv_ref3` are
fixed `f(a, b, c, d)` spilled as MSVC /Od spills every parameter, passing
`&b` to a callee that reads through it; `mv_over` overwrites R8's slot
first. Their callers take RDX, R8 and R9. `mv_printf` reads its format
from RCX and passes the va_list pointer: its callers take `(1)`.
