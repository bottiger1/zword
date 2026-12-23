# kept_result

`kept.so` (x86-64 ELF with DWARF, gcc 13.3.0) and `kept.dll` with `kept.pdb`
(x64 PE, MSVC 14.50 under Wine, `/GL` and `/LTCG`) are built by `build.sh` from
`kept.c`. Neither is run.

`note` returns nothing and does not touch RAX. The compiler sees that when it
compiles the callers and keeps a value of theirs in RAX over the call. In the
stored text, which has no types, that value is the call's result; with the
prototypes of the debug information a function that returns nothing has none, so
the text shown with them is partial.

| Function | kept.so | kept.dll | in RAX over the call of `note` |
|---|---|---|---|
| `kept` | 0x1010 | 0x180001010 | its result; MSVC inlined `note`, so no call is left |
| `reset` | 0x1030 | 0x180001030 | `p` |
| `plain` | 0x1050 | 0x180001050 | `p` |
| `done` | 0x1070 | 0x180001070 | nothing |
| `says` | 0x1090 | 0x180001090 | `p`; it names a string first |

SHA-256:

- `kept.so` 0c8b45c615f054cdc0ed4e50143ba469231ff6e2c3764d5fc6c0cfd66d40f8ef
- `kept.dll` 38b20ef63ce9ce6924779ec6d2d7e7e2aba313b4bc5cc8dd4191bba2fe48034d
- `kept.pdb` a42e09c18186312a403f39110fd203d175d78f325ff7eff5cc2bad579e21443b
