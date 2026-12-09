# x87

`x87.so` (x86-64 ELF) and `x87.dll` (x86-64 PE) are built by `build.sh`
from `x87.c` with zig 0.17.1 (`zig cc -O2 -fno-unroll-loops`, no runtime
libraries, stripped): the partial remainder loops GCC emits for `fmodf`,
`fmod`, `fmodl` and `remainderf` under `-ffast-math` (`fprem; fnstsw ax;
test ah, 4; jne` back), written in assembly because clang calls the
library instead; each returns 0, and `long double` widening, narrowing, negation,
absolute value, comparison and a `long double` result, which clang
compiles to x87 instructions. SHA-256
`663cea1df5d370df24a48979c98f0cec4769b74a97f1cf903fe2d61d2f183a9d`
(`x87.so`) and
`668d1691edb4ce8ea0bff9954879f5a569fc97f9459f453db06735e5c741fe53`
(`x87.dll`). Neither is ever run.

The PE build is MinGW's ABI, whose `long double` is the 80-bit format too;
it returns one through a hidden pointer.

| Function | ELF | PE |
|---|---|---|
| `rem_float` | 0x1650 | 0x180001000 |
| `rem_double` | 0x1670 | 0x180001020 |
| `rem_long` | 0x1690 | 0x180001040 |
| `frac_float` | 0x16b0 | 0x180001060 |
| `ieee_float` | 0x16d0 | 0x180001080 |
| `widen` | 0x16f0 | 0x1800010a0 |
| `narrow` | 0x1700 | 0x1800010b0 |
| `negate` | 0x1710 | 0x1800010c0 |
| `magnitude` | 0x1720 | 0x1800010d0 |
| `greater` | 0x1730 | 0x1800010e0 |
| `load` | 0x1750 | 0x180001100 |
