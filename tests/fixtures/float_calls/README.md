# float_calls

`calls.so` (x86-64 ELF) and `calls.dll` (x86-64 PE) are built by `build.sh`
from `calls.c` with zig 0.17.1 (`zig cc -O2 -fno-math-errno
-fvisibility=hidden`, no runtime libraries, stripped). SHA-256
`bf5dbf1e51daf9d5f8105e340121b94b56abd1c160201918161cc5bfaa13dc54`
(`calls.so`) and
`45970c32b14751becd53528ce80099c23455f8bb28ac294f67cda0cd99307649`
(`calls.dll`). Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `get_x` | 0x14d0 | 0x180001000 | MOVSS of a result from memory |
| `twice` | 0x14e0 | 0x180001010 | ADDSD of the parameter |
| `set_x` | 0x14f0 | 0x180001020 | stores the parameter; ELF: XMM0 unchanged at the return |
| `store_sum` | 0x1500 | 0x180001030 | stores a sum, returns 1 in EAX |
| `scale` | 0x1520 | 0x180001050 | MULSS of two parameters |
| `mix` | 0x1530 | 0x180001060 | integer and floating-point parameters interleaved |
| `use_calls` | 0x1560 | 0x180001090 | calls `mix` and `scale` with constants and a conversion |
| `apply` | 0x15b0 | 0x1800010f0 | indirect tail call with a constant second argument |
| `hyp` | 0x15c0 | 0x180001110 | two double parameters, SQRTSD |
| `use_hyp` | 0x15e0 | 0x180001130 | calls `hyp` and doubles its result |
| `forward_twice` | 0x14c0 | - | assembly: ADDSS before a test, an indirect tail jump on one path and a return on the other |
| `use_forward` | 0x1600 | - | tail call of `forward_twice` with a constant |
| `entry` | 0x1620 | 0x180001160 | exported (ELF), the image entry (PE) |
