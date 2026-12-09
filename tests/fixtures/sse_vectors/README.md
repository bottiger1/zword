# sse_vectors

`vectors.so` (x86-64 ELF) and `vectors.dll` (x86-64 PE) are built by
`build.sh` from `vectors.c` with zig 0.17.1 (`zig cc -O2 -msse2 -mno-sse3
-fno-unroll-loops -fno-math-errno`, no runtime libraries, stripped): SSE and
SSE2 bitwise operations and casts between `__m128`, `__m128d` and
`__m128i`, shuffles, unpacks and broadcasts, packed integer compares,
packs and arithmetic, and Microsoft x64 functions that return a packed
conversion with a caller that reads its low lane and one that reads the
whole vector. SHA-256
`fb0afaeef5fddcde18a4e7d4b8fb10dc8454740681ebf37e21362bedf06d3c3f`
(`vectors.so`) and
`4bbfef6652d266fd0b8ca021b1cc186fb4bbed08808048e8e294ab61ea9df03b`
(`vectors.dll`). Neither is ever run.

The PE passes `__m128` arguments by address; the ELF passes them in
registers. The compiler turns the mask arithmetic of `less_mask` into
`cmpnltps` and `andps` with a constant, and `magnitude_sum`'s `andnpd` of
`-0.0` into `andpd` with the complement.

| Function | ELF | PE |
|---|---|---|
| `blend` | 0x26c0 | 0x180001000 |
| `flip_signs` | 0x26d0 | 0x180001020 |
| `keep_bits` | 0x26e0 | 0x180001030 |
| `masked_add` | 0x26f0 | 0x180001040 |
| `less_mask` | 0x2700 | 0x180001050 |
| `zero_four` | 0x2720 | 0x180001070 |
| `select_add` | 0x2730 | 0x180001080 |
| `magnitude_sum` | 0x2750 | 0x1800010a0 |
| `truncated_product` | 0x2770 | 0x1800010c0 |
| `scaled_low` | 0x2780 | 0x1800010d0 |
| `low_bits` | 0x27a0 | 0x1800010f0 |
| `swap_halves` | 0x27b0 | 0x180001100 |
| `interleave_low` | 0x27c0 | 0x180001110 |
| `interleave_high` | 0x27d0 | 0x180001120 |
| `high_to_low` | 0x27e0 | 0x180001130 |
| `low_to_high` | 0x27f0 | 0x180001140 |
| `splat` | 0x2800 | 0x180001150 |
| `rotate_lanes` | 0x2810 | 0x180001160 |
| `horizontal_sum` | 0x2820 | 0x180001170 |
| `greater32` | 0x2840 | 0x180001190 |
| `greater16` | 0x2850 | 0x1800011a0 |
| `greater8` | 0x2860 | 0x1800011b0 |
| `equal32` | 0x2870 | 0x1800011c0 |
| `equal16` | 0x2880 | 0x1800011d0 |
| `equal8` | 0x2890 | 0x1800011e0 |
| `pack_unsigned` | 0x28a0 | 0x1800011f0 |
| `pack_signed16` | 0x28b0 | 0x180001200 |
| `pack_signed32` | 0x28c0 | 0x180001210 |
| `add_saturate_u8` | 0x28d0 | 0x180001220 |
| `add_saturate_u16` | 0x28e0 | 0x180001230 |
| `sub_saturate_u8` | 0x28f0 | 0x180001240 |
| `sub_saturate_u16` | 0x2900 | 0x180001250 |
| `add_saturate_i16` | 0x2910 | 0x180001260 |
| `sub_saturate_i8` | 0x2920 | 0x180001270 |
| `min_i16` | 0x2930 | 0x180001280 |
| `max_i16` | 0x2940 | 0x180001290 |
| `min_u8` | 0x2950 | 0x1800012a0 |
| `max_u8` | 0x2960 | 0x1800012b0 |
| `average_u8` | 0x2970 | 0x1800012c0 |
| `average_u16` | 0x2980 | 0x1800012d0 |
| `multiply_high` | 0x2990 | 0x1800012e0 |
| `multiply_high_unsigned` | 0x29a0 | 0x1800012f0 |
| `multiply_even` | 0x29b0 | 0x180001300 |
| `multiply_add` | 0x29c0 | 0x180001310 |
| `sum_differences` | 0x29d0 | 0x180001320 |
| `add_bytes` | 0x29e0 | 0x180001330 |
| `sub_quads` | 0x29f0 | 0x180001340 |
| `product16` | 0x2a00 | 0x180001350 |
| `and_not` | 0x2a10 | 0x180001360 |
| `byte_mask` | 0x2a20 | 0x180001370 |
| `shift_by` | 0x2a30 | 0x180001390 |
| `convert_for_lane` | 0x2a40 | 0x1800013a0 |
| `convert_for_vector` | 0x2a50 | 0x1800013b0 |
| `halved_first` | 0x2a60 | 0x1800013c0 |
| `store_converted` | 0x2a80 | 0x1800013e0 |
| `entry` | 0x2aa0 | 0x180001400 |
