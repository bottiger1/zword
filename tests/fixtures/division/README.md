# division

`div.so` (x86-64 ELF) and `div.dll` (x86-64 PE) are built by `build.sh`
from `div.c` with zig 0.17.1 (`zig cc -O2 -fvisibility=hidden`, no runtime
libraries, stripped). The functions divide as compilers do: DIV and IDIV
after `xor edx, edx`, `cdq` or `cqo`, multiply-and-shift sequences for
constant divisors (plain, with the add fixup, after a shift of the
dividend, signed with the sign correction), signed division by a power of
two (shifted sign and `cmovns` select), remainders as `x - q * d`, and the
high half of a one-operand MUL and its overflow flag. `wide_div` (assembly) divides RDX:RAX with
RDX an argument, which C cannot express. Neither file is ever run.

| Function | ELF | PE | Source |
|---|---|---|---|
| `wide_div` | 0x1590 | 0x180001000 | `div rcx` of an argument pair |
| `bucket` | 0x15a0 | 0x180001010 | `h % n`, unsigned 32 |
| `ratio` | 0x15b0 | 0x180001030 | `a / b`, signed 32 |
| `split` | 0x15c0 | 0x180001040 | both results of one IDIV |
| `bucket64` | 0x15d0 | 0x180001060 | `h % n`, unsigned 64 (with the 32-bit fast path) |
| `ratio64` | 0x1600 | 0x180001090 | `a / b`, signed 64 (with the 32-bit fast path) |
| `to_minutes` | 0x1620 | 0x1800010c0 | `s / 60`, signed 32 |
| `last_digit` | 0x1640 | 0x1800010e0 | `v % 10`, unsigned 32 |
| `per_week` | 0x1660 | 0x180001100 | `d / 7`, unsigned 32, add fixup |
| `half` | 0x1680 | 0x180001120 | `v / 2`, signed 64 |
| `eighth` | 0x16a0 | 0x180001140 | `v / 8`, signed 32, select |
| `per_kilo` | 0x16c0 | 0x180001160 | `v / 1000`, unsigned 64, shift first |
| `mod_prime` | 0x16f0 | 0x180001190 | `v % 1000000007`, unsigned 64 |
| `per_day` | 0x1720 | 0x1800011c0 | `s / 86400`, signed 64 |
| `rem_week` | 0x1750 | 0x1800011f0 | `d % 7`, signed 32 |
| `per_hundred` | 0x1780 | 0x180001220 | `v / 100`, unsigned 32 |
| `mulhi` | 0x17a0 | 0x180001240 | high half of a 64x64 product |
| `checked_bytes` | 0x17b0 | 0x180001250 | `n * 24` or all ones when MUL overflows (`cmovo`) |
