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

`saves_gcc.so` (gcc -O2, frame pointers kept), `saves_clang.so` (clang
-O2) and `saves_gcc_o0.so` (gcc -O0, every pointer kept in the frame) are
built by `build.sh` from `saves.c`:

- `fp_buf`, `realigned`, `keep_two`: saves beside a frame pointer indexing
  a local array within its bounds, into a realigned frame, and a slot
  pushed only to align the stack; hidden.
- `frame_out`, `vla`, `fp_index`, `fp_below`, `fp_lowered`, `fp_bytes`,
  `fp_walk`, `fp_raised`, `fp_kept`: the frame address handed to a call,
  RSP lowered by a variable size, and variable reads that may reach the
  saved RBP; shown.
- `fp_store`, `fp_kept_store`, `fp_handed`: stores that may overwrite the
  saved RBP, by an index, through a volatile local, and by a callee handed
  the frame address; shown.
- `ret_kept`, `fp_store`, `fp_kept_store`, `buf_trunc`: stores that may
  write the return address leave the function partial (`buf_trunc` joins
  a local array with the frame address cut to 32 bits and extended back);
  `buf_store`, a store into a local array by a bounded index, and
  `fp_handed` do not. Nor do `buf_index`, a store into a local array by an
  index of unknown range, `buf_kept`, the same through the array's address
  kept in a volatile local, and `buf_handed`, the same through the address
  a callee hands back: the header assumes these stay below the saves, and
  for `buf_handed` that the callee reaches only what it is handed.
