# own_ends

`build.sh` builds `own.c` into a library of the program's own and `calls.c`
into two images linked against it: `calls.dll` (MSVC 14.50, `/O2 /MD`) and
`calls.so` (GCC 14, `-O2`). Only those two and
`plug.so` are checked in.

`own.c` defines `terminate`, `err`, `errx`, `error` and, on Windows,
`ExitThread`. All of them return, though a C runtime, a C library or the
system has functions of these names that do not. In `calls.so`, `ExitThread`
and a static `quick_exit` are the program's own, and return as well.

Each `use_<name>` calls `<name>` when its value is negative, then goes on.
`stop_job`, `log_err` and, in `calls.dll`, `leave` end in a jump to an import.
Only `stop` never returns: it calls the C library's `abort`.

`plug.so` (GCC 14) is `plug.c`, linked against the C library alone, so its
`err`, `errx`, `error` and so on have a version of the C library. It is written for a program that defines those names itself, with
functions that return, and the loader binds them to that program: the version
does not say whose function runs. A program may define them, as neither
the C nor the POSIX standard reserves them. C does reserve `abort`, `exit` and
`_Exit`, and POSIX `_exit`, `pthread_exit` and `siglongjmp`, which the
`stop_<name>` functions call.
