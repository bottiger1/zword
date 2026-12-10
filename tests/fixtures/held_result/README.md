# held_result

`held.so` (x86-64 ELF shared object) is built by `build.sh` from `held.c`
with zig 0.17.1 (`zig cc -O2 -fvisibility=hidden`, no runtime libraries,
symbols kept). It is never run.

| Function | Address | Code |
|---|---|---|
| `note` | 0x13a0 | returns a value |
| `held` | 0x13c0 | keeps the first result of `note` in RBX across a second call, then `mov rax, rbx` before `ret` |
| `one` | 0x13f0 | `mov eax, 1` after its call of `note` |
| `dropped` | 0x1400 | returns nothing; RAX still holds what `note` returned |
| `entry` | 0x1420 | exported; calls the three and reads none of their results |

No caller reads the results of `held`, `one` and `dropped`, but only
`dropped` returns nothing: the other two write RAX for their returns alone,
which a compiler does only for a value the function returns.
