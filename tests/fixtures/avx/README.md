# avx

`vec.so` (x86-64 ELF) and `vec.dll` (x86-64 PE) are built by `build.sh`
from `vec.c` with zig 0.17.1 (`zig cc -O2 -mavx2 -mfma -ffp-contract=on
-fno-vectorize -fno-slp-vectorize -fno-unroll-loops -fno-math-errno`, no
runtime libraries, stripped): scalar double and single arithmetic in
VEX three-operand form, conversions, `__builtin_fma` with each sign (FMA3
132/213/231 forms), a polynomial of chained fused multiply-adds with
constants, and 128-bit packed intrinsics. SHA-256
`6b1274fa3cacced1e3c0b6fe650bfe43065a3966015011e5e3b860a6b6cd2f90`
(`vec.so`) and
`ed41d008b7e0993639d88b6bb22b8571e4b55babbe8587ff041e68b4fe1e1147`
(`vec.dll`). Neither is ever run.

With `-ffp-contract=on`, `scaled_diff`'s `a * b - c` becomes `vfmsub213sd`.
`widen_sum` converts with `vcvtsi2sd xmm1, xmm15, edi`, whose upper lane
comes from a register the function never set (it only breaks a dependency).

| Function | ELF | PE |
|---|---|---|
| `mul_add` | 0x19b0 | 0x180001000 |
| `mul_add_f` | 0x19c0 | 0x180001010 |
| `mul_sub` | 0x19d0 | 0x180001020 |
| `neg_mul_add` | 0x19e0 | 0x180001030 |
| `neg_mul_sub` | 0x19f0 | 0x180001040 |
| `poly` | 0x1a00 | 0x180001050 |
| `scaled_diff` | 0x1a30 | 0x180001080 |
| `ratio` | 0x1a40 | 0x180001090 |
| `narrow` | 0x1a60 | 0x1800010b0 |
| `widen_sum` | 0x1a70 | 0x1800010c0 |
| `root` | 0x1a90 | 0x1800010e0 |
| `truncate` | 0x1aa0 | 0x1800010f0 |
| `smaller` | 0x1ab0 | 0x180001100 |
| `add_pd` | 0x1ac0 | 0x180001110 |
| `mul_ps` | 0x1ad0 | 0x180001120 |
| `fmadd_pd` | 0x1ae0 | 0x180001130 |
| `fnmsub_ps` | 0x1af0 | 0x180001150 |
| `add_epi32` | 0x1b00 | 0x180001170 |
| `xor_si128` | 0x1b10 | 0x180001180 |
| `dot3` | 0x1b20 | 0x180001190 |
| `scale3` | 0x1b50 | 0x1800011c0 |
