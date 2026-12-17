# msvc_wide_enum

Synthetic names only, nothing from the reference images.

- `wide.dll` (2,048 bytes) and `wide.pdb`: `wide.c` built by `build.sh` with MSVC 14.50
  (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime
  (`cl /O2 /GS- /Z7 /TC`, `link /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /Brepro`),
  from `/tmp/zword-fixtures/msvc_wide_enum`. Two builds give the same code; the PDB and the four
  bytes of the DLL's debug stamp that hash it differ.
- `Signal` has 2,049 enumerators. MSVC writes them as two field lists, the second continuing to
  the first through `LF_INDEX`, and one `LF_ENUM` over an `int`. Stored as one entry, its
  enumerators are more than one annotation value holds. `signal_pick` returns a `Signal`,
  `signal_weigh` takes one, and `small_pick` returns the two-constant `Small`.
