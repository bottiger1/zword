# chars

`parse.so` (x86-64 ELF) and `parse.dll` (x86-64 PE) are built by
`build.sh` from `parse.c` with zig 0.17.1 (`zig cc -O2 -fvisibility=hidden
-fno-builtin`, no vectorising, no runtime libraries, stripped). `strlen` is
left undefined on ELF and imported from `msvcrt.dll` on PE, so its
prototype types the pointer the functions read their bytes through as
`const char *`. SHA-256
`0cb29ba21597116d58986f4c96e7ede21f4986224f1298eaea8430b2142d8f7b`
(`parse.so`) and
`1e35afde6b8fcbf5a2fcffd6409c5f5633b864bf066e8a129dab103981c00184`
(`parse.dll`). Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `count_commas` | 0x1470 | 0x180001000 | bytes of the string compared with `','` (loop unrolled by 4) |
| `classify` | 0x1520 | 0x1800010b0 | the first byte compared with `'\\'`, `'\''`, `' '`, `'('` |
| `untyped` | 0x1580 | 0x180001110 | an `unsigned` compared with 0x41 and 0x5c: stays hexadecimal |
