# void_proofs

Counter-examples to `void` and parameter claims, built by `build.sh` with
zig 0.17.1 (clang and lld). They are never run.

| File | Function | Address | Code | Truth |
|---|---|---|---|---|
| `icf_s.so` (`--icf=all`, stripped) | `api_both` (exported) | 0x1300 | `jmp 0x12f0` | returns `3 * x` |
| | `store_both<int>` / `store_both_ret` (folded) | 0x12f0 | `lea eax, [rdx + rdx*2]`; two stores; `ret` | only the void template's name is left, but the code returns `3 * x` to `api_both`'s callers |
| `icf_ctor_s.so` (as above, needs `libc.so.6`) | `api_fill` (exported) | 0x1320 | `jmp 0x1310` | returns `3 * v` |
| | `Pair::Pair(int)` / `fill_pair` (folded) | 0x1310 | computes `3 * v` in EAX | |
| `lifecycle_reltab.so` | `init_value` (`.init_array`) | 0x13f0 | returns `note(2)` | `call_rel` calls it through `rtab: .long init_value - rtab` and returns its result plus one |
| `volatile_drop.so` | `poll` | 0x13e0 | `mov rax, [g_status]; ret` (volatile) | its only caller ignores the result; the read must stay |
| `volatile_drop_lifecycle.so` | `a_vload` (`.init_array`) | 0x13e0 | a volatile load returned | the read must stay |
| | `a_load` (`.init_array`) | 0x13f0 | a store, then a volatile load returned | |
| `first_function.so` | `first` | 0x1350 | `call note`; a store; `ret` | the first function of the code segment; `entry` calls it and ignores the result, so it is `void` (the program header that maps the segment is no reference to it) |
| `returned_arg.so` / `.dll` | `low_of` (hidden) | 0x1340 (ELF) | `mov rax, rdi; ret` | returns `(int)a` |
| | `twice` (exported) | 0x1350 (ELF) | `call low_of; add eax, eax` | takes and passes on one argument |
| | `same` (exported) | 0x1360 (ELF) | `jmp low_of` | takes and passes on one argument |

Identical-code folding merges a function whose symbol says it returns nothing
with one that returns a value, so a symbol of a function the image defines is
no proof. A function the scan sees no direct call of may be reached through
references it cannot see (a table of 32-bit offsets). A returned load is a
result or a discarded volatile read; either way the text keeps it. A register
a function returns unchanged is one it reads.
