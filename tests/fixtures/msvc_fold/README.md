# msvc_fold

Synthetic names only, nothing from the reference images.

- `fold.dll` (3,072 bytes) and `fold.pdb`: `fold.c` built by `build.sh` with MSVC 14.50
  (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime
  (`cl /O2 /GS- /Z7 /TC`,
  `link /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /OPT:REF /OPT:ICF /INCREMENTAL:NO /Brepro`),
  from `/tmp/zword-fixtures/msvc_fold`.
- `tint(enum hue)` and `tone(enum tone)` have the same code, and `/OPT:ICF` leaves one copy.
  This PDB gives both procedures at that address. `use_both` calls `tone(1)` and `tint(2)`.
  `shade(enum hue)` has code of its own, and `use_shade` calls `shade(1)`.
