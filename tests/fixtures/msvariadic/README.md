# Microsoft x64 variadic functions

`va.c`, built by `build.sh` as `va.dll` (zig cc, x86_64-windows-gnu, -O2 without vectorizing or unrolling).
`v_sum(n, ...)` and `v_buf(out, n, ...)` spill the registers past their
fixed parameters to the home space and take va_start's pointer there;
their callers pass only the arguments they set. `fixed_addr` hands the
address of its fourth parameter's home slot to `peek`: that slot is a
parameter, read.
