# noreturn_chain

`chain.so` (x86-64 ELF) and `chain.dll` (x86-64 PE) are built by
`build.sh` from `chain.c` with zig 0.17.1 (`zig cc -O2
-fvisibility=hidden`, no runtime libraries, stripped), and `throw.so`
(x86-64 ELF) from `throw.cpp` (`zig c++`, the same flags, no C++ runtime).
SHA-256
`642421d54133a32d83cd9abb7b95defca2a7d88a41b3a5856e0835dc153c4afd`
(`chain.so`),
`75fa269d3c7494a02c5688dd684109f75b48e1c7afce454cccbb5206270f143b`
(`chain.dll`) and
`f65eab88a5522e8d3dc41f5a90a3cf29b761badd4358d0280bcb88546c801162`
(`throw.so`). None is ever run.

The `die_*` routines never return, but each reaches the process exit
(`exit`, `ExitProcess`) only through the routines below it: `die_memory`
is three calls above it, `die_deeper` four and `die_deepest` five. A
function that returns follows each routine, so a routine whose last call
is not known to end runs on into code that returns. The compiler places
nothing after a call to one of them: the next function (ELF), or the code
another branch jumps to or an `int3` (PE).

| Function | ELF | PE | Code |
|---|---|---|---|
| `xallocate` | 0x1b70 | 0x180001150 | returns a block, or calls `die_memory` as its last instruction |
| `xallocate_or_escape` | 0x1bd0 | 0x1800011c0 | the same with `escape`, which leaves through a pointer it calls and so has no proof |
| `configure` | 0x1c10 | 0x180001200 | calls `die_deepest`; the failure of its first probe, reached by a jump, is placed after the call |
| `check_twice` | 0x1c50 | 0x180001250 | calls `die_deepest` and `die_deeper` on two error paths, each placed after the other |

In `throw.so` the routines that only throw are the image's own (`fail`,
`fail_twice`, and `fail_guarded`, whose landing pad only runs a destructor
and resumes unwinding). Each caller places its own landing pad right after
the call, so code only an exception reaches follows it.

| Function | ELF | Code |
|---|---|---|
| `checked` | 0x16c0 | calls `fail` (allocates the exception and calls `__cxa_throw`) |
| `checked_deeper` | 0x1700 | calls `fail_twice`, which calls `fail` |
| `checked_guarded` | 0x1740 | calls `fail_guarded` |

`chain.so` and `throw.so` are linked with no library, so their `exit`,
`__cxa_throw` and `_Unwind_Resume` have no symbol version: whichever object
defines such a name first is called, and nothing proves that it does not
return. `build_gcc.sh` builds the same sources with GCC 14 and the C and C++
libraries into `chain_gcc.so` and `throw_gcc.so`, whose imports have the
versions of glibc, libstdc++ and libgcc. There the chains are proven:
`xallocate` is at 0x1340, `xallocate_or_escape` 0x13a0, `configure` 0x13d0,
`check_twice` 0x1410, `checked` 0x1320, `checked_deeper` 0x1380 and
`checked_guarded` 0x13e0.
