# zeroed_args

`zeroed.so` (x86-64 ELF) and `zeroed.dll` (x86-64 PE) are built by
`build.sh` from `zeroed.c` with zig 0.17.1 (`zig cc -O2
-fvisibility=hidden`, no runtime libraries, stripped). Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `record` | 0x1380 | 0x180001000 | reads four arguments |
| `visit` | 0x13a0 | 0x180001020 | reads its first argument; on one path zeroes the fourth argument register for its call of `record` (`xor ecx, ecx`, `xor r9d, r9d`) |
| `forward` | 0x13d0 | 0x180001050 | calls `visit` with its own first argument, setting no register |
| `entry` | 0x13f0 | 0x180001080 | exported (ELF), the image entry (PE) |

`visit` takes one argument: the zeroing idiom reads its register only to
clear it, so `forward` passes `visit` one argument and takes one itself.
