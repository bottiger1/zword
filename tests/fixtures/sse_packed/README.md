# sse_packed

`vec.so` (x86-64 ELF) and `vec.dll` (x86-64 PE) are built by `build.sh`
from `vec.c` with zig 0.17.1 (`zig cc -O2 -msse3 -fno-unroll-loops
-fno-math-errno`, no runtime libraries, stripped): SSE/SSE2/SSE3 packed
floating-point intrinsics, and two loops the compiler vectorises. SHA-256
`62b6dcadf8a4b31b3f53e36aa0069378d82598596b76a246aab7146b0ba369e2`
(`vec.so`) and
`ebcd10b0d82c28b84938b3b618bda90009a3751124958dda0018895835ac2c6c`
(`vec.dll`). Neither is ever run.

The PE passes `__m128` arguments by address; the ELF passes them in
registers. The compiler turns `select_less` into `minps` and the
symmetric `_mm_cmpunord_pd` of the PE into `cmpunordpd` with swapped
operands.

| Function | ELF | PE | Code |
|---|---|---|---|
| `add4` | 0x1950 | 0x180001000 | ADDPS |
| `sub4` | 0x1960 | 0x180001010 | SUBPS |
| `mul2` | 0x1970 | 0x180001020 | MULPD |
| `clamp4` | 0x1980 | 0x180001030 | MAXPS, MINPS |
| `root_of_ratio` | 0x1990 | 0x180001040 | DIVPS, SQRTPS |
| `inverse_root4` | 0x19a0 | 0x180001050 | RSQRTPS |
| `inverse4` | 0x19b0 | 0x180001060 | RCPPS |
| `inverse_root` | 0x19c0 | 0x180001070 | RSQRTSS |
| `select_less` | 0x19d0 | 0x180001080 | MINPS |
| `unordered2` | 0x19e0 | 0x180001090 | CMPUNORDPD |
| `not_less_scalar` | 0x19f0 | 0x1800010a0 | CMPNLTSS |
| `pair_sums` | 0x1a00 | 0x1800010b0 | HADDPS |
| `alternate` | 0x1a10 | 0x1800010c0 | ADDSUBPD |
| `add_arrays` | 0x1a20 | 0x1800010d0 | unaligned loads, ADDPS, unaligned store |
| `scale` | 0x1a40 | 0x1800010f0 | vectorised loop: MULPS, scalar MULSS tail |
| `axpy` | 0x1ac0 | 0x180001170 | vectorised loop: MOVDDUP, MULPD, ADDPD, scalar tail |
| `low_product` | 0x1b60 | 0x180001230 | MULSS (lane 0 of a packed product) |
| `from_ints` | 0x1b70 | 0x180001240 | CVTDQ2PS |
| `to_ints` | 0x1b80 | 0x180001250 | CVTTPS2DQ |
| `entry` | 0x1b90 | 0x180001260 | exported (ELF), the image entry (PE) |
