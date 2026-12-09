# names

`names.so` (x86-64 ELF, linked against glibc) and `names.dll` (x86-64 PE,
linked against the MinGW runtime) are built by `build.sh` from `names.c` with
zig 0.17.1 (`zig cc -O2`, no unrolling or vectorising, no builtins, no
sanitizers, stripped). Neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `names.so` | `95cb132eea90bcd48f4449fe589ed9390a49c4d9e83888a7df13a73909ef427c` |
| `names.dll` | `7241342fd075e696e5feacd3884d90e584d805efc6d5109cd9f7a98bbf8b4a1a` |

| Function | ELF | PE | Evidence for names |
|---|---|---|---|
| `load` | 0x15b0 | 0x180001000 | parameters passed to `open`/`read` (ELF) or `CreateFileA`/`ReadFile` (PE); the `CreateFileA` result |
| `copy` | 0x1600 | 0x180001090 | the `strlen` result, `malloc` result passed to `memcpy` (ELF; the PE build calls the CRT's own copies) |
| `sum` | 0x1640 | 0x1800010e0 | a counted `for` loop |
| `grid` | 0x1660 | 0x180001110 | an outer counted loop and an inner `do`/`while` (ELF); two `while` loops (PE) |
