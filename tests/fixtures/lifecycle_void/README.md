# lifecycle_void

`life.so` (x86-64 ELF shared object) is built by `build.sh` from `life.c`
with zig 0.17.1 (`zig cc -O2 -fvisibility=hidden`, no runtime libraries,
symbols kept). It is never run.

| Function | Address | Code |
|---|---|---|
| `note` | 0x1400 | returns a value |
| `setup` | 0x1420 | in `.init_array` (slot 0x2490); ends with a tail call of `note` |
| `teardown` | 0x1440 | in `.fini_array` (slot 0x24a0); stores after its call of `note` |
| `hooked` | 0x1460 | in `.init_array` (slot 0x2498), and `g_hook` holds its address too |
| `entry` | 0x1470 | exported; calls through `g_hook` |

The loader calls the functions of the lifecycle arrays and ignores their
results, so `setup` and `teardown` are `void`; `hooked` may be called
through `g_hook` by code that reads its result.
