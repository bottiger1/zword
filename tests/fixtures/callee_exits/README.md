# callee_exits

`exits.so` (x86-64 ELF, g++ 13.3.0) and `exits.dll` (x64 PE, MSVC 14.50 under
Wine) are built by `build.sh` from `exits.cpp` and `callers.cpp`. Neither is
run. Each function of `exits.cpp` has two parameters and leaves, or calls on,
in a way of its own; `to_<name>` in `callers.cpp` calls it with `a + 1` and
`b * 3`. A test declares every one of them with the first parameter only, as
the debug information of a function does that a linker folded with another one.

| Function | exits.so | caller | exits.dll | caller | `b * 3` |
|---|---|---|---|---|---|
| `returns` | 0x1060 | 0x1270 | 0x180001140 | 0x1800013d0 | not taken |
| `switches` | 0x1070 | 0x1290 | 0x180001170 | 0x180001410 | not taken |
| `traps` | 0x1110 | 0x12b0 | 0x180001200 | 0x180001430 | not taken, but stays: what follows a trap is not read |
| `jumps_read` | 0x1130 | 0x12d0 | 0x1800010f0 | 0x180001350 | not taken: jumps to `returns` |
| `sets_other` | 0x1140 | 0x12f0 | 0x180001150 | 0x1800013f0 | not taken: the import it calls gets 8 there |
| `jumps_import` | 0x1160 | 0x1310 | 0x1800010b0 | 0x1800012d0 | goes to an import |
| `jumps_pointer` | 0x1170 | 0x1330 | 0x1800010e0 | 0x180001330 | goes to a function pointer |
| `jumps_slot` | 0x1180 | 0x1350 | 0x180001110 | 0x180001390 | goes to a table's slot |
| `jumps_read_on` | 0x1190 | 0x1370 | 0x180001100 | 0x180001370 | goes to an import through `jumps_import` |
| `calls_import` | 0x11a0 | 0x1390 | 0x180001010 | 0x180001230 | goes to an import the function calls |
| `calls_pointer` | 0x11c0 | 0x13b0 | 0x180001070 | 0x180001290 | goes to a pointer the function calls |
| `calls_twice` | 0x11e0 | 0x13d0 | 0x180001090 | 0x1800012b0 | goes to an import after another call, which leaves it alone |
| `reads_after` | 0x1200 | 0x13f0 | 0x180001120 | 0x1800013b0 | read by the function after a call, which leaves it alone |
| `jumps_known` | 0x1210 | 0x1410 | 0x1800010c0 | 0x1800012f0 | not taken: jumps to the C library's `atoll` |
| `calls_known` | 0x1220 | 0x1430 | 0x180001030 | 0x180001250 | not taken: calls to the C library's `atoll` |
| `jumps_own` | 0x1240 | 0x1450 | 0x1800010d0 | 0x180001310 | goes to the `nan` of the program's own library, which has two parameters |
| `calls_own` | 0x1250 | 0x1470 | 0x180001050 | 0x180001270 | goes to the `nan` of the program's own library, which has two parameters |

SHA-256: `exits.so` a5274a9d9b3d931e3f353df4d7bc33baf65c6228af773eef5310531b68d2d320,
`exits.dll` 0389f012a7c63c27e1046ccc5a0701b9a096e471058395b46f560f3930342c43.
