# kept_result

`kept.so` (x86-64 ELF with DWARF, gcc 13.3.0) and `kept.dll` with `kept.pdb`
(x64 PE, MSVC 14.50 under Wine, `/GL` and `/LTCG`) are built by `build.sh` from
`kept.c`. Neither is run.

`note` returns nothing and does not touch RAX. The compiler sees that when it
compiles the callers and keeps a value of theirs in RAX over the call. zword
proves it from the code of `note` and reads that value after the call.

| Function | kept.so | kept.dll | in RAX over the call of `note` |
|---|---|---|---|
| `kept` | 0x1010 | 0x180001010 | its result; MSVC inlined `note`, so no call is left |
| `reset` | 0x1030 | 0x180001030 | `p` |
| `plain` | 0x1050 | 0x180001050 | `p` |
| `done` | 0x1070 | 0x180001070 | nothing |
| `says` | 0x1090 | 0x180001090 | `p`; it names a string first |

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

`deep.so`, `deep.dll` and `olddeep.dll` (with `deep.pdb` and `olddeep.pdb`) are
the same sources with `-DDEEP`: `note`, `pair` and `typed` first call `inner1`,
which calls `inner2`, which calls `inner3`. zword does not follow the chain to its
end. In the stored text, which has no types, the value in RAX is then the call's
result; with the prototypes of the debug information a function that returns
nothing has none, so the text shown with them is partial.

| Function | deep.so | deep.dll | | Function | olddeep.dll |
|---|---|---|---|---|---|
| `kept` | 0x1040 | 0x180001070 | | `after_note` | 0x1800010c0 |
| `reset` | 0x1060 | 0x180001090 | | `after_pair` | 0x1800010e0 |
| `plain` | 0x1080 | 0x1800010b0 | | `after_typed` | 0x180001100 |
| `done` | 0x10a0 | 0x1800010d0 | | `done` | 0x180001120 |
| `says` | 0x10c0 | 0x1800010f0 | | `note`, `pair` | 0x180001050, 0x180001070 |

SHA-256:

- `deep.dll` 3d112a7b733e1d0d66ae312f794e5a8300c74574f426cf18038446356b42817c
- `deep.pdb` 122862779bbbc0eb00768bfa813fd50816db844c1e1bb992e6d8279ca714795e
- `deep.so` 98a603dc1086c6df62647ee8e2f90ca5c84a99d110155dbeff06bff5b4ad3134
- `kept.dll` c5d85fef02efe085fba97e18cac7c7fc45b66babb9d1d41abdd11a1d2d37899a
- `kept.pdb` 5fc0dc84b8063acc90c6ca6073c6ea3200bf1c086346bd0aa83911999f560019
- `kept.so` aa1d80c95cc27d0eb715678d4e04fd80ecee171f0d01d9f9783610b3aee8d619
- `lines.so` a7f318d661ae4ebd365dada2b716e8ab4eb67203ca6a7db92df61132ea820e19
- `old.dll` 16357adc8cbce3376f2466e304a20a1c95b428068727cc70e1b0b845b3b8cf60
- `old.pdb` a0ee53c95cf6ae123a5f0bf314d974409c60d5a20aafbd1fad425b3e8a75972a
- `olddeep.dll` 6974406620e07c4c538ec91a70abb272d467c52c167e31a1e3b96cb52deb36e6
- `olddeep.pdb` cfc04d3ce7a14d4f5e09ed9362f2e4403825679147185bf32020c0e140effc4a
