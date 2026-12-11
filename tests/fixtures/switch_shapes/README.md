# switch_shapes

`sw.so` (x86-64 ELF) and `sw.dll` (x86-64 PE) are built by `build.sh` from
`sw.c` with zig 0.17.1 (`zig cc -O2 -fvisibility=hidden`, no runtime
libraries, stripped). Every function but `entry` is written in assembly:
jump table dispatches in the shapes compilers emit around a bounds check,
two that must not be read as tables, and a speculatively devirtualised
call in tail position. The ELF tables are in `.rodata`, the PE tables in
`.text` after their function. Neither file is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `sw_gap` | 0x1380 | 0x180001000 | `cmp; mov rbp, rsp; ja`: a frame instruction between the bounds check and its branch |
| `sw_shift` | 0x13c0 | 0x180001050 | `mov eax, x; shr eax, 3; cmp x, 0x1f; ja`: the index is the compared value shifted |
| `sw_shift_unaligned` | 0x1400 | 0x1800010a0 | as `sw_shift`, bound 0x1c |
| `sw_o0` | 0x1440 | 0x1800010f0 | unoptimised GCC: `lea rdx, [rax*4]`, `mov eax, [rdx+rax]`, `cdqe` |
| `sw_below` | 0x1490 | 0x180001160 | a `jae` guard |
| `sw_memory` | 0x14d0 | 0x1800011b0 | the guard compares memory, a register copy before the branch, the reload overwrites its base |
| `sw_wrapped` | 0x1510 | 0x180001200 | a shrink-wrapped prologue between the guard and the table load |
| `refuse_flags` | 0x1570 | 0x180001270 | `test` between the bounds check and its branch: not a table |
| `refuse_overwrite` | 0x15b0 | 0x1800012c0 | the compared register overwritten before the branch: not a table |
| `devirt` | 0x15f0 | 0x180001310 | `p->f()` devirtualised: a direct and an indirect jump in tail position |
| `known` | 0x1610 | 0x180001330 | the expected method |
| `sw_joined` | 0x1620 | 0x180001340 | the guard compares the low half of a join of two `shr eax` results, the dispatch indexes with the whole register; row 0 is the default |
