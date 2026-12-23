# Callees that call a function that cannot go on

Self-written source. Each function has two parameters and is declared with
the first only; its caller, compiled apart from it, sets both registers. The
question is whether the second argument may be left out of the call.

`off_end` and `stop` end in a path that cannot be reached
(`__builtin_unreachable()`, `__assume(0)`). GCC emits nothing there, neither
a return nor a trap: the bytes behind are the next function's, which uses
every argument register. `may_stop` calls `stop`, which does not return.
`over_end` and `over_stop` keep `b` in its register over the calls of
`off_end` and `may_stop`, which leave it alone, and then hand it to `keep`.

`loses` ends the same way, but has a call through a pointer on another path,
in its own code: `b` is lost there, and `after_loss` does not use it.

| function | ELF | its caller | PE | its caller | second argument |
|---|---|---|---|---|---|
| `over_end` | 0x126c | 0x12b3 | 0x180001318 | 0x180001370 | goes to `keep` |
| `over_stop` | 0x1283 | 0x12c5 | 0x180001338 | 0x180001388 | goes to `keep` |
| `after_loss` | 0x129a | 0x12d7 | 0x1800012a4 | 0x180001358 | not taken: lost in `loses` |

The ELF image has no symbol table: `.eh_frame` says where the functions end.

SHA-256: `ends.so` 5b4724fda19334224e852dc3d5793399847ec78d6613a897d08b486961b826b2,
`ends.dll` bd885a70f5b547aba25b1c03d2761fd15da6fa2f5fbb4a370a0d80bceebc8e3a.
