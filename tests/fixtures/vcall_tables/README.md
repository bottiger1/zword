# vcall_tables

Virtual calls whose table pointer the code leaves in a free argument
register, for `tests/onecall.rs`: the default text passes the table, the
readable view takes it as no argument, a marked guess. Built by `build.sh` with zig 0.17.1; the
build is reproducible. The callers are naked functions, so each body is the
shape the Microsoft compiler emits for the C++ in the comment above it. The
image is never run.

| File | From | SHA-256 |
|---|---|---|
| `vtab.dll` | `vtab.c`, `zig cc -target x86_64-windows-gnu -O2 -fomit-frame-pointer`, stripped | `79c25edbda476f79cfd59268ec372da3523fa935fda6b88887f402091090667d` |

| Function | Address | Code |
|---|---|---|
| `vt_tail` | 0x180001000 | loads a global object, sets edx and r8d, loads its table into r9 and jumps through slot 0x100 |
| `vt_call` | 0x180001020 | loads its parameter's table into rdx and calls through slot 0x18 |
| `vt_field` | 0x180001040 | loads a pointer from offset 8 of its parameter into rdx and calls through it: not loaded from the object: no guess |
| `vt_before` | 0x180001060 | the table in rdx, then sets r8d: a value set past the table keeps it an argument |
