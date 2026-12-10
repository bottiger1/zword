# inline_cmp

`cmp.so` (x86-64 ELF) and `cmp.dll` (x86-64 PE) are built by `build.sh`
from `cmp.c` with zig 0.17.1 (`zig cc -O2 -fvisibility=hidden`, no runtime
libraries, stripped). Every function but `entry` is written in assembly:
the string instructions compilers inline for `memcmp` and `memset`. On PE
each function first saves rdi and rsi and moves its arguments into the
System V registers. SHA-256 `ce97dc479bbf4f0a54e02cbe97229dea3ede185bfa2f109ce21bc8c37c5dbea6` (`cmp.so`) and `f5f3cd1f4d320dcca0a7dfa80646d997d9efd6121a76e34a336f8d7d6ec97a26` (`cmp.dll`).
Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `order` | 0x1320 | 0x180001000 | `repz cmpsb` of 11 bytes, then `seta` less `setb`: the sign of `memcmp` |
| `same` | 0x1340 | 0x180001030 | `repz cmpsb` of 5 bytes, then `sete` |
| `left` | 0x1360 | 0x180001060 | `repz cmpsb` of 7 bytes returning RCX after it (not a `memcmp`) |
| `zero_counted` | 0x1370 | 0x180001080 | `rep stosq` of 0, the count loaded from the second argument, returning RCX after it times itself |
| `same_words` | 0x1380 | 0x1800010a0 | `repz cmpsq` of 3 elements, then `sete`: equality of 24 bytes |
| `order_words` | 0x1390 | 0x1800010c0 | `repz cmpsq` of 3 elements, then `seta` (elements compare as integers: not a `memcmp`) |
