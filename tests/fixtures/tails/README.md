# tails

`tails.so` (x86-64 ELF) and `tails.dll` (x86-64 PE) are built by
`build.sh` from `tails.c` with zig 0.17.1 (`zig cc -O2
-fvisibility=hidden`, no runtime libraries, stripped). SHA-256
`c3b06ecb5e88c21ec0c2c066e097008ea3016bfbfb46ac8a313c8521216c2fba`
(`tails.so`) and
`a720397c9f82017766e15d1793ed20e04f866ed03c6a1c19015fdb9d5f733e79`
(`tails.dll`). Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `finish` | 0x14c0 | 0x180001030 | the shared tail call's target |
| `both_arms` | 0x14e0 | 0x180001040 | `if`/`else` whose second arm has an `if` of its own; both arms end in one tail call |
| `diamond` | 0x1530 | 0x180001090 | `if`/`else` whose arms end in one tail call |
