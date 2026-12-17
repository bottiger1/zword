# msvc_ltcg

Synthetic names only, nothing from the reference images.

- `ltcg.dll` (2,560 bytes) and `ltcg.pdb`: `ltcg.c` built by `build.sh` with MSVC 14.50
  (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime
  (`cl /O2 /GL /GS- /Z7 /TC`,
  `link /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /LTCG /OPT:REF /OPT:ICF /INCREMENTAL:NO /Brepro`),
  from `/tmp/zword-fixtures/msvc_ltcg`.
- `skip(int ignored, enum level l, enum pace p)` never reads `ignored`. Link-time code
  generation keeps the standard positions (`l` in edx, `p` in r8d) and the code reads only
  those two registers; the PDB lists the parameters' names in another order than their types.
  `use_skip` calls `skip(0, LEVEL_MID, PACE_FAST)` and `skip(7, LEVEL_TOP, PACE_SLOW)`.
