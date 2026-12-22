# integer_idioms

`ints.so` (x86-64 ELF, GCC 13.3 `-O2`) and `ints.dll` (x86-64 PE, Visual
C++ `/O2`) are built by `build.sh` from `ints.c`, without a runtime library
and without debug information. Each function is one line of integer C that
the compilers turn into other arithmetic. Neither file is ever run.

| Function | ELF | PE | What the compilers emit |
|---|---|---|---|
| `rem3` | 0x1000 | 0x180001080 | multiply high, `lea` for `q * 3`, `sub` |
| `urem3` | 0x1020 | 0x180001160 | the same, unsigned; `q * 2` as `t & -2` |
| `urem12` | 0x1040 | 0x180001140 | the same with `lea` and a shift |
| `rem2` | 0x1060 | 0x180001060 | the bias of a negative value; MSVC: a branch |
| `rem4` | 0x1070 | 0x1800010a0 | the same |
| `rem8_64` | 0x1090 | 0x1800010c0 | `cqo` and the bias at both ends |
| `half` | 0x10b0 | 0x180001010 | GCC adds the sign bit, MSVC subtracts the sign |
| `quarter_next` | 0x10c0 | 0x180001050 | a select or a bias over a sum |
| `times12` | 0x10d0 | 0x180001110 | `lea` and a shift |
| `times13` | 0x10e0 | 0x180001120 | `imul`, or `lea` twice |
| `times100` | 0x10f0 | 0x180001100 | `imul` |
| `count_at` | 0x1100 | 0x180001000 | a 12-byte stride: `lea`, then a scaled address |
| `key_at` | 0x1110 | 0x180001030 | the same with `movsxd` |
| `shift_right` | 0x1120 | 0x1800010f0 | `sar` by `cl` |
| `shift_left` | 0x1130 | 0x1800010e0 | `shl` by `cl` |
| `low_bits` | 0x1140 | 0x180001040 | a mask that is no remainder |
| `half_down` | 0x1150 | 0x180001020 | a shift that is no division |
| `two_values` | 0x1160 | 0x180001130 | a sum that is no multiple |
| `wide_times12` | 0x1170 | 0x180001180 | a 64-bit `lea` pair over a value one path sets to 0x80000000 |
