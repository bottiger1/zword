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

Round 2: `mv_two` is fixed `f(a, b, c, d) { return g2(&c, &d) + b; }` as
an optimising build homes c and d; `mv_c` passes `&c` only; `mv_b` passes
`&b`, `&c` and `&d`. `mv_two` and `mv_b` let two or three home addresses
go: their callers keep the registers they received.

`c_five` calls `v_sum(5, a, 2, 3, 4, 5)`: two variable arguments go on
the stack. `mv_c` and `mv_printf` hand one home address straight to a
callee with the spill above it used by nothing else, which compilers
emit only for va_start: they are taken for variadic, and their callers
pass what they set.

Round 3: `mv_pass` hands `&c` to `g_r9`, which also reads R9 as it came:
R9's spill is not dead, so the function is not variadic and `c_pass_p`
passes R8 and R9 on.
