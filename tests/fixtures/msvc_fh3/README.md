# msvc_fh3

Synthetic names only, nothing from the reference images.

- `fh3.dll` (sha256 `bfac50c403d72c4e41e7e660d83105090d3f8c38a7ee7cf5309be432fd4b1d4e`, 12,288 bytes):
  `fh3.cpp` built by `build.sh` with MSVC 14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine
  (`cl /nologo /O2 /EHs /MD /LD /d2FH4- /Brepro`), no PDB; two builds give the same bytes. `/d2FH4-`
  selects the FH3 tables (`__CxxFrameHandler3`), whose catch funclets return their continuation.
- Exports, in address order: `catch_any` (0x180001020, `catch (...)`), `catch_reference`
  (0x180001070, `catch (const Fault &)` and `catch (...)`, both continuing at 0x180001093),
  `catch_value` (0x1800010b0, `catch (int)`), `guarded_object` (0x180001100, a destructor in the try),
  `nested_try` (0x180001170, a try inside a try), `plain` (0x1800011e0, no try), `rethrow_some`
  (0x180001200, a catch that rethrows), `try_in_catch` (0x180001250, its catch funclet 0x180002030
  holds a try whose catch continues in that funclet at 0x180002048) and `two_exits` (0x1800012a0,
  a catch with a `return`: two continuations).
