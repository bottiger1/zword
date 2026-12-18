# eh_funclets

Functions whose C++ exception handler data names cleanup and catch
funclets. `funclets.cpp` builds with `build.sh` (cl 19.50, x64) twice:
`funclets_fh4.dll` with the FH4 tables MSVC emits by default, and
`funclets_fh3.dll` with the FH3 tables (`/d2FH4-`).

- `eh_cleanup` destroys two `Guard` objects when `may_throw` throws:
  MSVC emits a cleanup funclet per object (`eh_cleanup$dtor$0`, `$dtor$1`)
  that only loads the object's address and jumps to `~Guard`. A funclet
  that allocates no stack has no exception-directory row; only the FH3
  unwind map names it. The FH4 unwind map names `~Guard` and the object's
  frame offset instead, so in `funclets_fh4.dll` nothing names the cleanup
  funclets.
- `eh_catch` catches an `int` in a catch funclet (`eh_catch$catch$0`).
- `eh_both` has both, nested. The linker folds its cleanup funclets with
  those of `eh_cleanup`, whose code is the same.

Each `.map` is the linker map of its build (`/MAP`): it lists every
funclet by name and address, the addresses the tests expect.
