# Floating-point results one call leaves for the next

`results.exe` is a stripped x86-64 PE built from the hand-written
`results_pe.s`, and `results.so` a stripped x86-64 ELF shared object built
from `results_elf.s`, both by `build.sh` (zig 0.17.1, LLD). The builds are
reproducible:

| File | Bytes | SHA-256 |
| --- | --- | --- |
| `results.exe` | 2,048 | `2b379a5740935997896a93d16c641554dae8d3cbcf257a11cf33371cd78366c4` |
| `results.so` | 1,848 | `3a314d303577be0aee1e9379472cb53abe59944d8ba62c8bd9058ae16542d7c0` |

Neither is ever run.

`results.exe` (Microsoft x64; `scale` at `0x140001030` reads XMM0 and RDX,
`count` at `0x140001040` reads RCX):

| Function | What reaches the second call's XMM0 |
| --- | --- |
| `chain` `0x140001050` | what `scale` returned |
| `chain_indirect` `0x140001080` | what `scale` returned; the target, through a pointer, is unknown |
| `chain_unread` `0x1400010b0` | what `scale` returned; `count` does not read XMM0 |
| `chain_join` `0x1400010e0` | what `scale` returned on one path, a loaded float on the other |
| `chain_loop` `0x140001120` | a loaded float on the first trip, what `scale` returned after |

`results.so` (System V):

| Function | What it shows |
| --- | --- |
| `pass_pair` `0x1350` | both results of `get_pair` handed on to `sum_pair`, which reads XMM0 and XMM1 |
| `print_made` `0x1370` | the variadic `report` takes one double; its register save area is no evidence it takes XMM1 |
| `chain_join` `0x13a0` | `sum_pair` reached from `get_one` on one path and from a load on the other; `sum_pair` also reads XMM1, which the call does not show (partial) |
