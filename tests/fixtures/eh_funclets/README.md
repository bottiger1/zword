# eh_funclets

Functions whose C++ exception handler data names cleanup and catch
funclets. `build.sh` builds the images (cl 19.50, x64).

`funclets.cpp`: `funclets_fh4.dll` with the FH4 tables MSVC emits by
default, `funclets_fh3.dll` with the FH3 tables (`/d2FH4-`), and
`funclets_o1.dll` with FH3 tables at `/O1`, where no padding separates the
functions and the unwind map alone shows where a cleanup funclet starts.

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

`leaf.cpp`: `~Leaf` has no exception-directory row, and only the `jmp` of
the cleanup funclets of `first` and `second` reaches it. In
`leaf_pad1_*.dll` one INT3 separates it from the constructor before it, in
`leaf_pad0_*.dll` nothing does. The `_1` build of each differs from the
`_0` build only in the body of `~Leaf`.

`delay.cpp` (`delay.dll`): the linker's delay-load tail merge ends in a
`jmp` to the `jmp rax` right after the range its exception-directory row
declares, which starts no function.

`breaks.cpp` (`breaks_0.dll`, and `breaks_1.dll` with an edited tail of
`joined`): leaves without a row whose own `__debugbreak` INT3 stands
between a `ret` and code that only a jump of the same leaf reaches.

`cold.cpp` (`cold_0.exe`; `cold_1.exe` with an edited cold part of `walk`,
`cold_2.exe` with one of `flag`): a profile-guided build, which splits
leaves without a row into a hot part that ends in a jump and a cold part
far away. `~Held` is split as well, and the FH4 table of `use` names it.
The linker map does not list the cold parts.

Each `.map` is the linker map of its build (`/MAP`): it lists every
funclet by name and address, the addresses the tests expect.
