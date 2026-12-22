# callee_exits

`exits.so` (x86-64 ELF, g++ 13.3.0) and `exits.dll` (x64 PE, MSVC 14.50 under
Wine) are built by `build.sh` from `exits.cpp` and `callers.cpp`. Neither is
run. Each function of `exits.cpp` has two parameters and leaves, or calls on,
in a way of its own; `to_<name>` in `callers.cpp` calls it with `a + 1` and
`b * 3`. A test declares every one of them with the first parameter only, as
the debug information of a function does that a linker folded with another one.

| Function | exits.so | caller | exits.dll | caller | `b * 3` |
|---|---|---|---|---|---|
| `returns` | 0x1050 | 0x1230 | 0x180001110 | 0x180001360 | not taken |
| `switches` | 0x1060 | 0x1250 | 0x180001140 | 0x1800013a0 | not taken |
| `traps` | 0x1100 | 0x1270 | 0x1800011d0 | 0x1800013c0 | not taken, but stays: what follows a trap is not read |
| `jumps_read` | 0x1120 | 0x1290 | 0x1800010c0 | 0x1800012e0 | not taken: jumps to `returns` |
| `sets_other` | 0x1130 | 0x12b0 | 0x180001120 | 0x180001380 | not taken: the import it calls gets 8 there |
| `jumps_import` | 0x1150 | 0x12d0 | 0x180001090 | 0x180001280 | goes to an import |
| `jumps_pointer` | 0x1160 | 0x12f0 | 0x1800010b0 | 0x1800012c0 | goes to a function pointer |
| `jumps_slot` | 0x1170 | 0x1310 | 0x1800010e0 | 0x180001320 | goes to a table's slot |
| `jumps_read_on` | 0x1180 | 0x1330 | 0x1800010d0 | 0x180001300 | goes to an import through `jumps_import` |
| `calls_import` | 0x1190 | 0x1350 | 0x180001010 | 0x180001200 | goes to an import the function calls |
| `calls_pointer` | 0x11b0 | 0x1370 | 0x180001050 | 0x180001240 | goes to a pointer the function calls |
| `calls_twice` | 0x11d0 | 0x1390 | 0x180001070 | 0x180001260 | goes to an import after another call, which leaves it alone |
| `reads_after` | 0x11f0 | 0x13b0 | 0x1800010f0 | 0x180001340 | read by the function after a call, which leaves it alone |
| `jumps_known` | 0x1200 | 0x13d0 | 0x1800010a0 | 0x1800012a0 | not taken: jumps to an import with one parameter |
| `calls_known` | 0x1210 | 0x13f0 | 0x180001030 | 0x180001220 | not taken: calls to an import with one parameter |

SHA-256: `exits.so` 42ec805d444737b1b52d7c190d781d76d570e98a6977fa8af866982216e2c678,
`exits.dll` 52ac1844845becc0902b7be0ebd32895310a6d0635c4f12301e77e50bc9a6df2.
