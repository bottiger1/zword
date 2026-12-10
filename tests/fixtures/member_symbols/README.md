# member_symbols

`members.so` (x86-64 ELF) and `members.dll` (x86-64 PE) are built by
`build.sh` from `members.cpp` with zig 0.17.1 (`zig c++ -O2`, no runtime
libraries, stripped). The classes are exported, so their members keep
their Itanium symbols in the dynamic symbol table and the export table.
Both keep their RTTI. The build is reproducible.
SHA-256: `members.so`
`e479f8d1a9c899c8c1d040728e4cca652d313dd944490bbf1a16634c31670003`,
`members.dll`
`0d1b38d2b026fdc5ecc11970597ad77bc2253fa5c7a3f4295dfc9796981ed52e`.

| Function | ELF | PE | What its symbol says about `this` |
|---|---|---|---|
| `Widget::from_handle(Handle*)` | 0x1be0 | 0x180001070 | nothing: it is static, and its parameter points to a `Handle` |
| `Widget::scale(long)` | 0x1c00 | 0x180001090 | nothing: it is not static, but its symbol reads like a static member's |
| `Widget::peek(long) const` | 0x1c20 | 0x1800010a0 | it takes one: only a non-static member is const |
| non-virtual thunk to `Both::other()` | 0x1c50 | 0x1800010c0 | its `this` points to `Both`'s `Other` base (0x18 on ELF, 0x10 on PE) |
