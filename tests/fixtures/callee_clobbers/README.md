# callee_clobbers

`clobbers.so` (x86-64 ELF, g++ 13.3.0) and `clobbers.dll` (x64 PE, MSVC 14.50
under Wine) are built by `build.sh` from `clobbers.cpp`, `large.cpp`,
`handler.cpp` and `callers.cpp`. Neither is run. Each function of the table has
two parameters; `to_<name>` in `callers.cpp` calls it with `a + 1` and `b * 3`.
A test declares every one of them with the first parameter only.

A call of an import (`atoll` of the C library, `one` and `two` of the program's
own) or through a pointer leaves no argument register a compiler relies on:
`one_path` and `over_known` save `b` over it. Nor does a function that makes
such a call or writes the register, on any path. The call of `note`, whose code
the compiler sees, leaves `b` in its register, and so does the TLS descriptor's
resolver that `tls` calls in the ELF image.

| Function | clobbers.so | caller | clobbers.dll | caller | `b * 3` |
|---|---|---|---|---|---|
| `then_import` | 0x11a0 | 0x1470 | 0x1800011d0 | 0x180001480 | not taken: lost at `atoll` |
| `then_pointer` | 0x11d0 | 0x1490 | 0x180001200 | 0x1800014a0 | not taken: lost at `atoll` |
| `then_seen` | 0x1200 | 0x14b0 | 0x180001230 | 0x1800014c0 | not taken: `note` leaves it, `atoll` does not |
| `then_calls` | 0x12f0 | 0x14d0 | 0x180001190 | 0x180001440 | not taken: `calls` has 2 there and may call through a pointer |
| `then_ends` | 0x1310 | 0x14f0 | 0x1800011b0 | 0x180001460 | not taken: `ends` has 2 there and calls an import, in a loop without an end |
| `one_path` | 0x1230 | 0x1510 | 0x1800010c0 | 0x180001380 | goes to `two`; `atoll` is called on one path |
| `over_seen` | 0x1270 | 0x1530 | 0x180001170 | 0x180001420 | goes to `two`, in its register over the call of `note` |
| `over_known` | 0x1290 | 0x1550 | 0x180001120 | 0x1800013e0 | goes to `two`, saved over the call of `atoll` |
| `tls` | 0x12c0 | 0x1570 | 0x180001260 | 0x1800014e0 | goes to `two` |
| `over_chain` | 0x1330 | 0x1590 | 0x180001100 | 0x1800013c0 | goes to `two`, in its register over the calls of `chain` and `note` |
| `over_address` | 0x13e0 | 0x15b0 | 0x1800012d0 | 0x1800013a0 | the same; the ELF image calls both through a register that holds the address |
| `over_moved` | 0x1350 | 0x15d0 | 0x180001150 | 0x180001400 | goes to `takes` as its first argument, after the call of `note` |
| `handles` | 0x10cc | 0x15f0 | 0x1800012f0 | 0x180001360 | read by the handler only, from a saved register or the frame |

SHA-256: `clobbers.so` 0f004075e9115d593d9fbb0dc2fd717f74aa23f9e1008ad18cc9958809771654,
`clobbers.dll` ad5fa64224094e3ebf02e50a5e728470db2654863c10d4eb7d2e4154b64db080.
