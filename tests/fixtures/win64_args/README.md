# Microsoft x64 stack argument fixture

`args.exe` is a stripped x86-64 PE built from `args.c` by `build.sh` (zig
0.17.1, `zig cc -target x86_64-windows-gnu -O2 -fno-inline`). The build is
reproducible: SHA-256
`1201be70fda0d8882a5fba8f1bd363bffca5965250ec33a1a58a986bb7e79f77`. The
executable is never run.

| Address | Function | Stack parameters it loads |
|---|---|---|
| 0x140001000 | `add6` | entry RSP + 0x28 and + 0x30 (through RBP) |
| 0x140001030 | `pick5` | entry RSP + 0x28 |
| 0x140001040 | `call6` | none; calls `add6` with two stack arguments |
| 0x140001080 | `wrap6` | its own fifth and sixth, handed to `add6` |
| 0x1400010b0 | `keep_d` | none; sets only RCX before calling `pick5` |
| 0x1400010e0 | `through` | none; calls through a pointer with one stack argument |
| 0x140001120 | `start` | the entry |
