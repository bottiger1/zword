# scalar_moves

`moves.so` (x86-64 ELF, g++'s C compiler 13) and `moves.dll` (x86-64 PE,
MSVC 19.50) are built by `build.sh` from `moves.c`. SHA-256
`d9c00080254cb77b870ce86b1b8c7d0b25cfc1a644f4799c7bc257edce7fdb5e`
(`moves.so`) and
`ae4728dd10239058d63bad564e97653a2d964490ade60b65976330a3c40f6dd7`
(`moves.dll`). Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `fmem`, `dmem` | 0x1000, 0x1010 | 0x180001010, 0x180001000 | MOVSS, MOVSD load returned |
| `imem`, `qmem` | 0x1020, 0x1030 | 0x180001020, 0x1800010b0 | the low bits of an integer vector returned |
| `store_f` | 0x1040 | 0x180001150 | the result of `fmem` stored with MOVSS |
| `store_d` | 0x1060 | 0x180001130 | the result of `dmem` stored with MOVSD |
| `store_i` | 0x1080 | 0x180001170 | the result of `imem` stored with MOVD |
| `store_q` | 0x10a0 | 0x180001190 | the result of `qmem` stored with MOVQ |
| `round_f`, `round_fl` | 0x10c0, 0x10d0 | 0x1800010e0, 0x1800010f0 | CVTSS2SI to 32 and 64 bits |
| `round_d`, `round_dl` | 0x10e0, 0x10f0 | 0x1800010c0, 0x1800010d0 | CVTSD2SI to 32 and 64 bits |
| `sink` | 0x1100 | 0x180001110 | takes the address of a local |
| `local` | 0x1120 | 0x180001030 | a local of three floats and an integer |
| `scaled` | 0x1190 | 0x180001100 | MULPS by a vector of read-only data, in `_RDATA` in the PE |
