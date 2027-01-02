# PE x64 chained unwind fixture

`split.exe` is a stripped x86-64 PE built from the hand-written `split.s` by
`build.sh` (zig 0.17.1, `zig cc -target x86_64-windows-gnu`, LLD). The build
is reproducible: 3,072 bytes, SHA-256
`5e497c45d53e2786a00faf0de1ac27b3d0f8b30a2dde0b35665e9cc8ed3872fa`. The
executable is never run.

Its exception directory, read with `objdump -s -j .pdata`:

| Row | Begin | End | Unwind | Code | Chained to |
| --- | --- | --- | --- | --- | --- |
| 1 | `0x140001000` | `0x140001023` | `0x2020` | `main` | - |
| 2 | `0x140001030` | `0x140001043` | `0x2028` | `parse_name` | - |
| 3 | `0x140001050` | `0x140001059` | `0x2034` | `check` | - |
| 4 | `0x140001064` | `0x140001074` | `0x2038` | `parse_name_more` | row 2 |
| 5 | `0x140001074` | `0x140001087` | `0x2048` | `parse_name_cold` | row 2 |
| 6 | `0x140001087` | `0x14000109b` | `0x2058` | `check_slow` | row 3 |

`report` (`0x140001060`) is a leaf without a row. `parse_name` reaches rows 4
and 5 with its frame allocated, so its graph holds their code. `check` jumps
to row 6 with nothing allocated, as in a tail call, but row 6 is chained to
its own row: a part of it, which its graph holds too.
