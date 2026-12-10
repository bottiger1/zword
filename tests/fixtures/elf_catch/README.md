# elf_catch

`catch.so` is built by `build.sh` from `catch.cpp` with zig 0.17.1
(`zig c++ -target x86_64-linux-gnu -O2 -shared -fPIC`, no standard
library, stripped). The build is reproducible.

| Function | What it has |
|---|---|
| `three_clauses` | one try block catching `const zoo::Animal &`, `const char *` and `...` |
| `nested` | a try block inside another, the inner catch rethrowing (`throw;`) |
| `whole` | a function-try-block |
| `guarded` | two objects with destructors in the frame, the inner one's cleanup going on in the outer one's |
| `single` | one try block with one catch clause, `const Failure &` |
| `any` | one try block whose only clause catches every type and returns |
| `again` | one try block whose catch of every type rethrows (`throw;`) |
| `reads` | a handler that reads through a pointer parameter, as the body does |

`std::exception`'s type_info is an import (bound by an `R_X86_64_64`
relocation); the others are defined in the object. Clang adds a catch of
every type around `__cxa_end_catch` in `nested`'s landing pad, whose
handler calls the routine that ends in `std::terminate`.
