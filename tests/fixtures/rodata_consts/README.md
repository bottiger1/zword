# rodata_consts

`consts.dll` (x86-64 PE) is built by `build.sh` from `consts.c` with the
Microsoft compiler, cl 19.50 under Wine (`cl /O2 /GS- /MD /LD /Brepro`,
no entry point, linked against the dynamic CRT import library so that
`malloc` is an import). SHA-256
`8e8fa95d6a8209ac3cbabde071c11c73f98496a694d9b0101a9a48d2cfbbb527`. It is
never run. Synthetic names only, nothing from the reference images.

`.rdata` starts at 0x180002000 and holds the import address table (its
first 16 bytes), the pointer table that two base relocations cover
(0x180002020 and 0x180002028), and the constants. `.data` at 0x180003000
is writable.

| Function | Address | Code |
|---|---|---|
| `around` | 0x180001000 | MULSD by 0.375 at 0x180002038 on both sides of an indirect call |
| `global_scale` | 0x180001030 | MULSS by the writable `.data` float at 0x180003000 |
| `iat_bits` | 0x180001060 | MULSD and ADDSD by the IAT slot of `malloc` at 0x180002000 |
| `poke` | 0x180001080 | stores to the `.rdata` float at 0x180002030, then MULSS by it |
| `spread` | 0x1800010a0 | one MOVSS of 1.25f at 0x180002034 into XMM2, four MULSS by it with stores between |
| `table_bits` | 0x1800010e0 | MULSD by the relocated pointer slot at 0x180002028 |
