# wide_stores

`wide.so` (x86-64 ELF) and `wide.dll` (x86-64 PE) are built by `build.sh`
from `wide.c` with zig 0.17.1 (`zig cc -O2 -fvisibility=hidden`, no runtime
libraries, stripped). Every function but `entry` and `bark_impl` is written
in assembly: 16-byte SSE stores the way compilers merge two adjacent 8-byte
stores. On PE each function first saves rdi and rsi and moves its arguments
into the System V registers. SHA-256 `90d6a1f58691b0cebe008b6ba02d0dd129a77009091dcd08244940416788ad91` (`wide.so`) and `dd189645c0c743c2a0656a44240b72f8f804760c1a05f2df9adc5e11b2d8229a`
(`wide.dll`). Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `init_named` | 0x1360 | 0x180001000 | two `lea [rip + ...]` joined by `punpcklqdq` and stored, then 16 zero bytes |
| `pair_store` | 0x1390 | 0x180001040 | the second and third arguments joined and stored at the first + 8 |
| `global_pair` | 0x13b0 | 0x180001060 | a 64-bit load and an address joined and stored |
| `vector_add` | 0x13d0 | 0x180001090 | `paddd` result stored (a vector: stays whole) |
| `narrow_store` | 0x13f0 | 0x1800010b0 | `movd` of a 32-bit argument stored (stays whole) |
| `copy16` | 0x1400 | 0x1800010d0 | a 16-byte load stored (a copy: stays whole) |
| `pointer_pair` | 0x1410 | 0x1800010f0 | 16 bytes of writable data stored (stays whole) |
| `swap_halves` | 0x1420 | 0x180001110 | a 16-byte load whose halves are stored apart (`movq`, `movhps`), XMM0 then cleared: loaded one half at a time |
