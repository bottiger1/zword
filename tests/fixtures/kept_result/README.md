# kept_result

`kept.so` (x86-64 ELF with DWARF, gcc 13.3.0) and `kept.dll` with `kept.pdb`
(x64 PE, MSVC 14.50 under Wine, `/GL` and `/LTCG`) are built by `build.sh` from
`kept.c`. Neither is run.

`note` returns nothing and does not touch RAX. The compiler sees that when it
compiles the callers and keeps a value of theirs in RAX over the call. A
parameter kept there is shown as that parameter. The text of `kept` in the ELF
file returns nothing, so it is partial when shown with the prototype.

| Function | kept.so | kept.dll | in RAX over the call of `note` |
|---|---|---|---|
| `kept` | 0x1010 | 0x180001010 | its result; MSVC inlined `note`, so no call is left |
| `reset` | 0x1030 | 0x180001030 | `p` |
| `plain` | 0x1050 | 0x180001050 | `p` |
| `done` | 0x1070 | 0x180001070 | nothing |
| `says` | 0x1090 | 0x180001090 | `p`; it names a string first |

`string.so` is `string.c`, built as `kept.so`: `says` (0x1010) names a string and
keeps its result in RAX over the call of `note`.

`lines.so` is `kept.c` with `-g1`: the DWARF names the functions, at the
addresses of `kept.so`, without their parameters and types. `old.dll` with
`old.pdb` is `old.c`, whose `note` and `pair` have old-style definitions. In both a
type `void name(void)` belongs to a compiled function that takes parameters, and
is no sign of a routine in assembly.

| Function | old.dll | in RAX over the call |
|---|---|---|
| `after_note` | 0x180001050 | `p` |
| `after_pair` | 0x180001070 | `p` |
| `after_typed` | 0x180001090 | `p` |
| `done` | 0x1800010b0 | nothing |

SHA-256:

- `kept.so` 0c8b45c615f054cdc0ed4e50143ba469231ff6e2c3764d5fc6c0cfd66d40f8ef
- `kept.dll` 38b20ef63ce9ce6924779ec6d2d7e7e2aba313b4bc5cc8dd4191bba2fe48034d
- `kept.pdb` a42e09c18186312a403f39110fd203d175d78f325ff7eff5cc2bad579e21443b
- `lines.so` a7f318d661ae4ebd365dada2b716e8ab4eb67203ca6a7db92df61132ea820e19
- `string.so` 57d5bf5c8e3933de817b570f525d8b55b8e6d5c7ab376ca856a541779ff11d73
- `old.dll` 43d289e6df018b3e2aaa557a3921dea4db9e9605b0c39e46adccd18a66a073cc
- `old.pdb` d504f5aef596664d33b354e7a3bb6b12e6a3e537efa735902db22b9fbc5a640e
