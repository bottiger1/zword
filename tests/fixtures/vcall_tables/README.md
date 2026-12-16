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
| `ops.dll` | `ops.c`, `build_msvc.sh`: cl 19.50 `/O2 /GS- /Brepro`, link `/DLL /NOENTRY /NODEFAULTLIB /Brepro` (reproducible) | `2ed7657eac032bb554e519230571e978238276e654c95d2cfb9203fc2ab59a07` |

| Function | Address | Code |
|---|---|---|
| `vt_tail` | 0x180001000 | loads a global object, sets edx and r8d, loads its table into r9 and jumps through slot 0x100 |
| `vt_call` | 0x180001020 | loads its parameter's table into rdx and calls through slot 0x18 |
| `vt_field` | 0x180001040 | loads a pointer from offset 8 of its parameter into rdx and calls through it: not loaded from the object: no guess |
| `vt_before` | 0x180001060 | the table in rdx, then sets r8d: a value set past the table keeps it an argument |

`ops.dll`, C objects whose first field points at their operations table
(the table is a real argument; the code cannot tell it from a virtual
call's scratch use):

| Function | Address | Code |
|---|---|---|
| `op_loop` | 0x180001000 | reads the table once, then calls through it in a loop with R8 set and the object read again each time |
| `op_reread` | 0x180001050 | reads the table through a holder, calls a hook, then passes the object read from the holder again: may not be the object the table came from, so no guess |
| `op_run` | 0x180001090 | `mov rax, [rcx]; mov rdx, rax; call [rax]`: slot 0, nothing after the table |
| `op_stop` | 0x1800010b0 | `mov r8d, edx; mov rdx, rax; call [rax + 8]`: R8 set for the call, so the table is an argument |
