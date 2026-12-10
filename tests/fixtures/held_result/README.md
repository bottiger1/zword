# held_result

`held.so` (x86-64 ELF shared object) is built by `build.sh` from `held.c`
with zig 0.17.1 (`zig cc -O2 -fvisibility=hidden`, no runtime libraries,
symbols kept). It is never run.

| Function | Address | Code |
|---|---|---|
| `note` | 0x1460 | returns a value |
| `held` | 0x1480 | keeps the first result of `note` in RBX across a second call, then `mov rax, rbx` before `ret` |
| `one` | 0x14b0 | `mov eax, 1` after its call of `note` |
| `dropped` | 0x14c0 | returns nothing; RAX still holds what `note` returned |
| `entry` | 0x14e0 | exported; calls the three and reads none of their results |
| `pass_on` | 0x1510 | hands its argument on to the import `ext_read` only |
| `via` | 0x1520 | exported; calls `pass_on` with its own argument unchanged |

No caller reads the results of `held`, `one` and `dropped`, but only
`dropped` returns nothing: the other two write RAX for their returns alone,
which a compiler does only for a value the function returns.

`pass_on`'s reads show no argument (what an import reads is not known), so
the call in `via` prints `pass_on(?)`, and `via`'s declaration says that it
lists only the registers its own code reads.
