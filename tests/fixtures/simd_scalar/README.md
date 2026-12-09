# simd_scalar

`simd.so` (x86-64 ELF) and `simd.dll` (x86-64 PE) are built by `build.sh`
from `simd.c` with zig 0.17.1 (`zig cc -O2 -msse2 -mno-sse3
-fno-unroll-loops -fno-math-errno`, no runtime libraries, stripped). They
hold scalars read from and written through XMM registers: the low lanes of
packed integer results moved to general registers, truncating and packed
conversions with and without VEX encodings, a byte mask of a compare,
lane shifts by a register count, shuffles returned in XMM0 together with
callers that read the whole register or only its low lane, x87 remainder
loops followed by calls that leave ST0 unknown, and a status word compare
returned in AL. Functions written in assembly keep the instruction forms
compilers emit for those operations. SHA-256
`141fb08be82d0d451812b83ab6705945912d935bb76ba7b58b2a202d0cf6f82f`
(`simd.so`) and
`4bbc9f35939782f11e994438fce1c172477093b8d0b246fb667579e528b13deb`
(`simd.dll`). Neither is ever run.

`swap_pairs` and `second_lane` are hidden and have no name in either file.

| Function | ELF | PE |
|---|---|---|
| `low_bits` | 0x18a0 | 0x180001000 |
| `low_bits_wide` | 0x18c0 | 0x180001020 |
| `low_word` | 0x18e0 | 0x180001040 |
| `truncate_sse` | 0x1900 | 0x180001060 |
| `truncate_vex` | 0x1910 | 0x180001070 |
| `convert_vex` | 0x1920 | 0x180001080 |
| `widen_vex` | 0x1930 | 0x180001090 |
| `widen_sse` | 0x1940 | 0x1800010a0 |
| `equal_bytes` | 0x1950 | 0x1800010b0 |
| `shift_right` | 0x1960 | 0x1800010d0 |
| `shift_left` | 0x1970 | 0x1800010f0 |
| `shift_signed` | 0x1980 | 0x180001110 |
| `swap_pairs` | 0x1990 | 0x180001130 |
| `second_lane` | 0x19a0 | 0x180001140 |
| `use_pairs` | 0x19b0 | 0x180001150 |
| `use_lane` | 0x19d0 | 0x180001180 |
| `rem_then_call` | 0x19f0 | 0x1800011b0 |
| `rem_then_sink` | 0x1a20 | 0x1800011e0 |
| `rem_above` | 0x1a50 | 0x180001210 |
