# msvc_catch

Synthetic names only, nothing from the reference images.

- `catch.dll` (sha256 `f281b228ecd7fd4c6a0015f0a638035dba06a84cedf699c8920c047d7e8826c5`, 9,216 bytes):
  `catch.cpp` built by `build.sh` with MSVC 14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine
  (`cl /nologo /O2 /EHsc /MD /LD`), no PDB; two builds give the same bytes. `guarded_flag` (0x180001000)
  and `guarded_step` (0x180001040) call through a pointer inside a try region whose `catch (...)` continues
  in the function (FH4); `plain_step` (0x180001060) has no try region.
