# wide_stores

`wide.so` (x86-64 ELF) and `wide.dll` (x86-64 PE) are built by `build.sh`
from `wide.c` with zig 0.17.1 (`zig cc -O2 -fvisibility=hidden`, no runtime
libraries, stripped). Every function but `entry` and `bark_impl` is written
in assembly: 16-byte SSE stores the way compilers merge two adjacent 8-byte
stores. On PE each function first saves rdi and rsi and moves its arguments
into the System V registers. SHA-256 `1ea2423040828c2f000b51d0c7780cf8fd38dbb1ee8868c06a2c61301807ddd4` (`wide.so`) and `7fe654383f319f52d60059532bef721a1d9ed22361a5116543f6380674d928a4`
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
