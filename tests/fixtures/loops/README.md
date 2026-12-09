# loops

`loops-O2.so`, `loops-O0.so` (x86-64 ELF) and `loops-O2.dll`, `loops-O0.dll`
(x86-64 PE) are built by `build.sh` from `loops.c` with zig 0.17.1 (`zig cc
-O2` or `-O0`, no unrolling or vectorising, no sanitizers,
`-fvisibility=hidden`, no runtime libraries, stripped). Neither is ever run.
SHA-256:

| File | SHA-256 |
|---|---|
| `loops-O2.so` | `ef8281f81c2a9711e20f48941b2badaf6d32a24f2265a7231c3213d611663073` |
| `loops-O0.so` | `52b6d67d39429fcf270dcd3ae8b66670acdc03e3644fedeba24ae742ccf991e2` |
| `loops-O2.dll` | `e49541c66bdd1506714c89faee8f8a77d6b00df9151b8bd889ddf2fcc9f1300d` |
| `loops-O0.dll` | `8ea1e4f1981d1ca79fb40c52b1b698482c38b39f1b1380b3ebab6c06f93d3b46` |

| Function | O2 ELF | O0 ELF | O2 PE | O0 PE | Shape |
|---|---|---|---|---|---|
| `sum` | 0x1450 | 0x1430 | 0x180001000 | 0x180001000 | counted, signed bound: guard, bottom test `!=` |
| `count_old` | 0x1480 | 0x1480 | 0x180001030 | 0x180001050 | pointer walk to an end pointer |
| `find` | 0x14b0 | 0x14d0 | 0x180001060 | 0x1800010a0 | two exits |
| `fill` | 0x14e0 | 0x1520 | 0x180001090 | 0x180001100 | counted, unsigned bound, stores only |
| `list_sum` | 0x1510 | 0x1560 | 0x1800010c0 | 0x180001150 | linked list walk |
| `nested` | 0x1530 | 0x15a0 | 0x1800010e0 | 0x180001190 | nested, `continue` and an inner `break` |
| `first_zero` | 0x15a0 | 0x1640 | 0x180001150 | 0x180001240 | counter read after the loop |
| `digits` | 0x15d0 | 0x1680 | 0x180001180 | 0x180001290 | `do`/`while` in the source |
| `even_sum` | 0x1600 | 0x16c0 | 0x1800011b0 | 0x1800012d0 | step of two, `<` |
| `entry` | 0x1620 | 0x1710 | 0x1800011e0 | 0x180001320 | exported (ELF), the image entry (PE) |
