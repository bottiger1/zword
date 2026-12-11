# lifecycle_void

`life.so` (x86-64 ELF shared object) is built by `build.sh` from `life.c`
with zig 0.17.1 (`zig cc -O2 -fvisibility=hidden`, no runtime libraries,
symbols kept). It is never run.

| Function | Address | Code |
|---|---|---|
| `note` | 0x1440 | returns a value |
| `setup` | 0x1460 | in `.init_array` (slot 0x24f8); ends with a tail call of `note` |
| `teardown` | 0x1480 | in `.fini_array` (slot 0x2510); stores after its call of `note` |
| `hooked` | 0x14a0 | in `.init_array` (slot 0x2500), and `g_hook` holds its address too |
| `again` | 0x14b0 | in `.init_array` (slot 0x2508); stores after its call of `note`; `entry` calls it and ignores the result |
| `entry` | 0x14d0 | exported; calls through `g_hook`, then `again` |

The loader calls the functions of the lifecycle arrays as
`void (*)(int, char **, char **)` and ignores what they leave, but a function
no instruction calls may still be reached through references the scan does
not see (a table of 32-bit offsets, say), so the slots are evidence, not
proof: `setup` and `teardown` are inferred `void`, and so is `again`, which
also has a direct call that ignores the result; their texts keep the values
and claim no type. `hooked` may be called through `g_hook` by code that reads
its result.
