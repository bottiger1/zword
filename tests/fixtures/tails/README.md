# tails

`tails.so` (x86-64 ELF) and `tails.dll` (x86-64 PE) are built by
`build.sh` from `tails.c` with zig 0.17.1 (`zig cc -O2
-fvisibility=hidden`, no runtime libraries, stripped). SHA-256
`85a127d10d5e7b16d7f55e84ca9f303ba18633df7a7c7473760d2e4135c2e238`
(`tails.so`) and
`3f409ac3c5c3809011b04d28fd1196dc93c44aa3311af38eeb515664256bb827`
(`tails.dll`). Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `finish` | 0x1530 | 0x180001030 | the shared tail call's target |
| `both_arms` | 0x1550 | 0x180001040 | `if`/`else` whose second arm has an `if` of its own; both arms end in one tail call |
| `diamond` | 0x15a0 | 0x180001090 | `if`/`else` whose arms end in one tail call |
| `checked` | 0x15e0 | 0x1800010d0 | `if (a \|\| b) call;` then one return that loads |
