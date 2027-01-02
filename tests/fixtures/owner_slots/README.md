# owner_slots

`slots.c` built by `build.sh` as `slots.dll` with MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`)
under Wine with msvc-wine, without the C runtime. Synthetic names only; never run.
SHA-256: `f2e39a1d14ac530abf8b491dc37852df6d8311fc52b5e1c15f65562f748d1f1b`.

Rows of the exception directory (`objdump -p`) that are parts of a function:

| Starts at | Function | What it is | Its `rsp` below the function's entry |
|---|---|---|---|
| 0x18000106f | `home` | what follows `if (a == 3)`; `u` is at `rsp + 0x50` | 0x48 |
| 0x1800011ef | `saves` | the loop; saves `rbx` at `rsp + 0x60` and `r12` at `rsp + 0x70` | 0x58 |
