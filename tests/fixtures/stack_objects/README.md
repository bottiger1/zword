# stack_objects

`stack.so` (x86-64 ELF) and `stack.dll` (x86-64 PE) are built by `build.sh`
from `stack.c` with zig 0.17.1 (`zig cc -O2`, no runtime libraries,
stripped). The build is reproducible: SHA-256
`971a4685088248e41935be485b12c888a39814cb6714af482047a801467c7cd8`
(`stack.so`) and
`a0fc35f8505177ce6724fffcef938145bad0e1b306104773548844acd6c10ae0`
(`stack.dll`). Neither is ever run. zig keeps the frame pointer, which
zword folds into the entry stack pointer.

| Function | ELF | PE | Frame |
|---|---|---|---|
| `fill` | 0x17b0 | 0x180001010 | none |
| `use` | 0x1860 | 0x1800010c0 | none |
| `eight` | 0x1900 | 0x180001170 | stack parameters read at 32 bits |
| `buffer` | 0x1930 | 0x1800011b0 | a 24-byte buffer only callees touch |
| `indexed` | 0x1960 | 0x1800011e0 | an array read at a variable index; a scalar passed by address |
| `init_dog` | 0x19a0 | 0x180001220 | none |
| `dog` | 0x19d0 | 0x180001250 | a structure a callee fills, read member by member |
| `vsum` | 0x19f0 | 0x180001280 | `va_start` |
| `dynamic` | 0x1b10 | 0x1800013d0 | `alloca` |
| `aligned` | 0x1b50 | 0x180001410 | a frame realigned to 64 bytes |
| `entry` | 0x1b90 | 0x180001450 | exported (ELF), the image entry (PE) |

The PE also holds `___chkstk_ms` at 0x180001000, a stub of the stack probe
MinGW code calls before a variable allocation.
