# packed_shifts

`shifts.so` (x86-64 ELF, g++'s C compiler 13) and `shifts.dll` (x86-64 PE,
MSVC 19.50) are built by `build.sh` from `shifts.c`. SHA-256
`79aaa97b9a40bfd154ecc49be27c45c66084fcbca57e74d6763969b8135d18e5`
(`shifts.so`) and
`c567b62343be0c11ea36c3b85f71b68666ecf4928d96d1eb04a4facde08f54a5`
(`shifts.dll`). Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `left16` | 0x1000 | 0x180001010 | PSLLW by 3 |
| `left32` | 0x1010 | 0x180001020 | PSLLD by 31 |
| `left64` | 0x1020 | 0x180001030 | PSLLQ by 52 |
| `right16` | 0x1030 | 0x180001040 | PSRLW by 15 |
| `right32` | 0x1040 | 0x180001050 | PSRLD by 23 |
| `right64` | 0x1050 | 0x180001060 | PSRLQ by 32 |
| `signed16` | 0x1060 | 0x180001070 | PSRAW by 8 |
| `signed32` | 0x1070 | 0x180001080 | PSRAD by 31 |
| `signs` | 0x1080 | 0x180001090 | a register shifted and read before the shift |
| `lane` | 0x10b0 | 0x180001000 | PSRLD of which one lane is read |
