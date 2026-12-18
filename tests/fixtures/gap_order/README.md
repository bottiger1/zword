# gap_order

Functions that only their place in the code identifies, after a function
that moved far. The tests diff these builds with `--no-names`: the
exported names only tell the test which function is which.

`order.c` builds with `build.sh` (cl 19.50, gcc 13.3), base and `-DEDIT`:

- `go_a0` .. `go_a18`, of code no other function shares, are in the same
  order in both builds.
- Between each two of them sits `go_t0` .. `go_t17`, all of the same code
  and called by none.
- `go_moved` is the same in both builds; base defines it first and EDIT
  last, so it moves from the start of the code to its end.
- `go_gone`, right after `go_moved` in base, is not in EDIT; `go_added`,
  right after `go_moved` in EDIT, is not in base. They differ in one
  constant.

Every function is exported. cl links with `/OPT:NOICF` and gcc compiles
with `-fno-ipa-icf`, so the eighteen functions of the same code stay
apart. Each build keeps the order of the source: gcc with
`-fno-toplevel-reorder`, cl with each function in a section of its own
(`/Gy`) that the linker places by `/ORDER`. The gcc builds are stripped
of the symbol table.
