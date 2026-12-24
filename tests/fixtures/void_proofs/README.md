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
| `first_function.so` | `first` | 0x1350 | `call note`; a store; `ret` | the first function of the code segment; `entry` calls it and ignores the result, so it is inferred `void` (the program header that maps the segment is no reference to it) |
| `rax_copy.so` (GCC 13.3 `-Os` assembly, `rax_copy.s`) | `list_unlink` (hidden) | 0x123c | `mov rax, rdi` at the entry, read as `l` on every path but the sentinel's, which returns | returns nothing; its only caller ignores RAX |
| | `list_reset` (hidden) | 0x12d6 | `mov rax, [rdi+0x10]; inc eax; ret` | returns `count + 1`, which its only caller ignores |
| `shared_tail.dll` (stripped) | `init_all` (exported) | 0x180001000 | two calls of 0x180001040, then `jmp 0x180001040` | returns nothing; the leaf it jumps to has no unwind entry and no name, so without the two calls the jump reads as one into `init_all`'s own code |
| | `obj_init` (static) | 0x180001040 | `mov rax, rcx`; two stores; `ret` | returns `o` |
| `crt_registered.dll` (stripped; `crt_registered_pe.s`, the MSVC C runtime's shapes) | `c_init` (in the `_initterm_e` table) | 0x1800011c0 | `call read_flag; ret` | returns an `int` (`_PIFV`) |
| | `dyn_init_a` (in the `_initterm` table) | 0x1800011f0 | constructs `obj`, then `jmp atexit` with `dtor_a` | returns nothing (`_PVFV`) |
| | `dtor_a` (given to `atexit` only) | 0x180001210 | `jmp obj_dtor`, which returns `this` | returns nothing |
| | `dyn_init_b`, `dyn_init_c` (in the `_initterm` table) | 0x180001220, 0x180001230 | a copy left in RAX; `jmp atexit` with `dtor_b` | return nothing |
| | `dtor_b` | 0x180001250 | given to `atexit`, but `dyn_init_c` also stores its address | not proven |
| | `dyn_init_shared` | 0x180001260 | in the table, and called by `api_reinit`, which reads EAX | not proven |
| | `peek_entry` | 0x180001290 | in a table `api_peek` also loads an entry of and calls | not proven |
| | `fake_entry` | 0x1800012c0 | in a table only `fake_initterm` gets, which keeps each result | not proven |
| `returned_arg.so` / `.dll` | `low_of` (hidden) | 0x1340 (ELF) | `mov rax, rdi; ret` | returns `(int)a` |
| | `twice` (exported) | 0x1350 (ELF) | `call low_of; add eax, eax` | takes and passes on one argument |
| | `same` (exported) | 0x1360 (ELF) | `jmp low_of` | takes and passes on one argument |

Identical-code folding merges a function whose symbol says it returns nothing
with one that returns a value, so a symbol of a function the image defines is
no proof. A function the scan sees no direct call of may be reached through
references it cannot see (a table of 32-bit offsets). A returned load is a
result or a discarded volatile read; either way the text keeps it. A register
a function returns unchanged is one it reads. A register a function sets
and reads on another path than the one to a return is a temporary there,
not a result. What code another function starts at sets for its return is
that function's result, whichever function jumps there.

The C runtime calls the functions of the tables it is given (`_initterm`,
`_initterm_e`) and the functions registered with `atexit` with no argument,
as the types those routines declare: `_PVFV` returns nothing, `_PIFV` an
`int`. A function the runtime alone reaches has the type it is registered
as; one that something else also reaches, or whose table something else
reads, does not. `fake_initterm` is not `_initterm`: it keeps what each entry
returns.
