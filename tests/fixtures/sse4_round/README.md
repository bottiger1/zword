# sse4_round

`round.so` (x86-64 ELF) and `round.dll` (x86-64 PE) are built by
`build.sh` from `round.c` with zig 0.17.1 (`zig cc -O2 -msse4.1
-fno-unroll-loops -fno-math-errno`, no runtime libraries, stripped): the C
rounding functions the compiler inlines as ROUNDSS and ROUNDSD, and the
SSE4.1 packed sign and zero extensions. SHA-256
`c7dcaaf65f3ce888eba538b0be22d081de0b1faf263cd716945220f9e61473d2`
(`round.so`) and
`14e11296d6fb5dbf2616844c84e8e205950612d0ed32e466e6fd369e89a03d24`
(`round.dll`). Neither is ever run.

The PE passes `__m128i` arguments by address, so its extensions read
memory; the ELF passes them in registers.

| Function | ELF | PE | Code |
|---|---|---|---|
| `floor_single` | 0x16d0 | 0x180001000 | ROUNDSS 9 |
| `ceil_double` | 0x16e0 | 0x180001010 | ROUNDSD 10 |
| `trunc_single` | 0x16f0 | 0x180001020 | ROUNDSS 11 |
| `rint_double` | 0x1700 | 0x180001030 | ROUNDSD 4 |
| `nearbyint_double` | 0x1710 | 0x180001040 | ROUNDSD 12 |
| `roundeven_single` | 0x1720 | 0x180001050 | ROUNDSS 8 |
| `floor_sum` | 0x1730 | 0x180001060 | ADDSD, ROUNDSD 9, MULSD |
| `widen_bytes` | 0x1750 | 0x180001080 | PMOVSXBW |
| `widen_words_unsigned` | 0x1760 | 0x180001090 | PMOVZXWD |
| `widen_dwords` | 0x1770 | 0x1800010a0 | PMOVSXDQ |
| `widen_loaded` | 0x1780 | 0x1800010b0 | PMOVZXBD from 32 bits of memory |
| `entry` | 0x1790 | 0x1800010c0 | exported (ELF), the image entry (PE) |
