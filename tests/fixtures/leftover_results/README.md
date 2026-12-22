# leftover_results

`results.dll` (x86-64 PE, Visual C++ 19.44 `/O2`) is built by `build.sh`
from `results.c`, without a runtime library and without debug information.
It is never run. The return types are those of the source; RAX at each
return is what the disassembly shows.

| Function | Returns | RAX at its returns |
|---|---|---|
| `v_copy_count` | nothing | the value it stored and stepped |
| `v_call_then_store` | nothing | a call's result it stored before another store |
| `v_two_paths` | nothing | the call's result, or a loaded value it stored |
| `v_walk` | nothing | a call's result it tested, or the entry value |
| `r_last_call` | `int` | the result of the call it ends with (a jump) |
| `r_next_limit` | `int` | a load only the return reads |
| `r_find` | a pointer | a copy only the return reads |
| `b_check` | a byte | AL alone written on one path, a tested byte on another |
| `r_old_count` | `int` | the value it stepped and stored: the code of a `void` function too |
| `r_zero` | `int` | the zero it stored: the code of a `void` function too |

What zword can say of `v_copy_count`, `v_two_paths`, `r_old_count` and
`r_zero` is a doubt or a marked guess either way: another source with the
other return type compiles to the same instructions.
