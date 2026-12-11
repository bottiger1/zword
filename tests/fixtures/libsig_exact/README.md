# libsig_exact

Exact and inexact library signature matches (`tests/libsig.rs`). `build.sh`
builds, with zig 0.17.1 at `-O2 -fno-stack-protector`, the static library
`lib.c` for x86-64 Linux (`liblsx.a`, musl) and Windows (`liblsx-win.a`,
MinGW ABI), and `prog.c` linked with it into a static, stripped program for
each (`prog.elf`, `prog.exe`). Never run.

What the tests expect of a set built from each library and applied to its
program:
- `lsx_lookup` (its table's bytes confirm it) and `lsx_outer` (it calls only
  `lsx_lookup`) are exact; `user_lookup`, the same code reading another
  table, is refuted.
- `lsx_alloc` calls `malloc` and `abort`: in `prog.elf` nothing names them,
  so it and its wrapper `lsx_alloc_array` are inexact; in `prog.exe` they
  are imports and both are exact.
- `lsx_twin_a` and `lsx_twin_b` have the same code: each copy is ambiguous.
- `lsx_zero` is too small to name.

SHA-256: `prog.elf`
`eebe08e006a762a5a8c2684399bfc73c8d8b4211bcb94cd0f0cc16523d559fa9`, `prog.exe`
`e21ed6c3cc7485448bc67abd28ff85aa75f273097302e6c3ed248b6a68476a74`, `liblsx.a`
`065b3a1887042c70ac00d8978609d32e70f31e2d889a5bd744f52611674d78a1`,
`liblsx-win.a` `15a48c0ae8e62ece731e7dd64dcd9c7b3628f187a8f6eced523a5505cb755248`.
