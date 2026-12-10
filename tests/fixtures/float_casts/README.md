# float_casts

`casts.so` (x86-64 ELF) and `casts.dll` (x86-64 PE) are built by `build.sh`
from `casts.c` with zig 0.17.1 (`zig cc -O2 -fno-math-errno`, no runtime
libraries, stripped). SHA-256
`dd1c077251e237154b8ad8ea6d34f4a8e3e8effc64ddf5219926eb4d09b09751`
(`casts.so`) and
`d465b525d4614dcf010428fac7941dd24e8d8fdbf3333b3b2abf182c3934bbfa`
(`casts.dll`). Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `below_int` | 0x14f0 | 0x180001000 | CVTTSS2SI, signed compare |
| `whole` | 0x1510 | 0x180001020 | CVTTSS2SI, CVTSI2SS |
| `halve` | 0x1530 | 0x180001040 | CVTTSD2SI, IDIV |
| `widen` | 0x1540 | 0x180001050 | CVTTSS2SI, CDQE (ELF; `long` is 32-bit on Windows) |
| `twice` | 0x1550 | 0x180001060 | a 64-bit (ELF) or 32-bit (PE) parameter |
| `pass_int` | 0x1560 | 0x180001070 | CVTTSS2SI into the argument register, a call |
| `call_int` | 0x1580 | 0x180001090 | CVTTSS2SI into the argument register, a tail call through a pointer |
| `entry` | 0x1590 | 0x1800010a0 | exported (ELF), the image entry (PE) |
