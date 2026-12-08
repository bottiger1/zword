# float_scalar

`float.so` (x86-64 ELF) and `float.dll` (x86-64 PE) are built by `build.sh`
from `float.c` with zig 0.17.1 (`zig cc -O2 -fno-math-errno`, no runtime
libraries, stripped). SHA-256
`d4964c421f0c302594d54a651302ec575e89da7d8e0db145c00f6634c0438d9a`
(`float.so`) and
`df6a6e927643de52971c545447e3cff44ac5308f1dba4066573b2ebf9103501b`
(`float.dll`). Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `lerp` | 0x1920 | 0x180001000 | SUBSS, MULSS, ADDSS |
| `norm` | 0x1940 | 0x180001020 | MULSD, ADDSD, SQRTSD |
| `clamp_to_int` | 0x1970 | 0x180001050 | UCOMISS and JA, CVTTSS2SI |
| `same`, `differ` | 0x19a0, 0x19c0 | 0x180001080, 0x1800010a0 | CMPEQSS, CMPNEQSS |
| `below`, `at_most`, `not_below` | 0x19e0-0x1a00 | 0x1800010c0-0x1800010e0 | UCOMIS and SETA, SETAE, SETBE |
| `pick_equal` | 0x1a10 | 0x1800010f0 | UCOMISS, JNE and JP to one place |
| `pick_differ` | 0x1a30 | 0x180001110 | UCOMISD, JNE then JNP |
| `smaller`, `larger` | 0x1a50, 0x1a60 | 0x180001140, 0x180001150 | MINSS, MAXSD |
| `widen_add`, `from_ints`, `narrow` | 0x1a70-0x1aa0 | 0x180001160-0x180001190 | CVTSS2SD, CVTSI2SS, CVTSD2SS |
| `negate`, `magnitude` | 0x1ab0, 0x1ac0 | 0x1800011a0, 0x1800011b0 | XORPS and ANDPS with a mask |
| `scale` | 0x1ad0 | 0x1800011c0 | loads and stores of lanes through a pointer |
| `entry` | 0x1b00 | 0x1800011f0 | exported (ELF), the image entry (PE) |
