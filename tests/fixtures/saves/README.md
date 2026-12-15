# saves

`saves.so` is built by `build.sh` from `saves.s` with zig 0.17.1. The build
is reproducible.

- `over_save`, `over_save_fence`: a store over the saved RBP before
  `pop rbp` (`fp = __builtin_frame_address(0); fp[0] = x;`). The save is no
  save: the store prints and RBP is left changed.
- `kept_save`: a save read back unchanged stays hidden.
- `clobber_rbp`: RBP left holding the argument.
- `pop_over_return`: `push rdi; pop qword ptr [rsp]` writes RDI over the
  return address.
- `lea_add`, `lea_store`, `lea_fence`: the return address through
  `[rdx - 16]` after `lea rdx, [rsp + 16]`, changed, overwritten, and
  written back unchanged.
- `self_jump`: a self tail jump pops its saves, jumps back to its own entry
  and pushes them again: the slots keep the entry values, and no register
  is left changed.
- `over_jump`, `over_jump_some`: a store over the saved RBP (on every path,
  or on one) before a jump back to the entry; the push there saves the
  changed value again, and RBP is left changed.
