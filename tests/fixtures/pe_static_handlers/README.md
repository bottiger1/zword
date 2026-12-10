# PE x64 language handlers linked into the image

`handlers.exe` is a stripped x86-64 PE built from the hand-written
`handlers.s` by `build.sh` (zig 0.17.1, `zig cc -target x86_64-windows-gnu`,
LLD). The build is reproducible: 2,560 bytes, SHA-256
`1ba19878fab69bf6ef00411dc11aeaab5a2127179a6f951c21086f2f08e3e7a5`. The
executable is never run.

Its exception directory names three language handlers that no import or
export names, as a statically linked C runtime leaves them. Each stores
through its first argument, so its code does not identify it.

| Handler | Owners | Handler data |
| --- | --- | --- |
| `0x140001030` | `0x140001090`, `0x1400010a0` | FH3 FuncInfo (magic `0x19930522`), one state whose cleanup is `0x140001070` |
| `0x140001040` | `0x1400010c0`, `0x1400010e0` | C scope table, one `__except (1)` row each |
| `0x140001050` | `0x140001100`, `0x140001110` | an FH3 FuncInfo for the first, a C scope table for the second |

The first two are identified by their owners' data. The third is not: its
owners disagree.
