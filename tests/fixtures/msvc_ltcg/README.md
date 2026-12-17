# msvc_ltcg

Synthetic names only, nothing from the reference images.

- `ltcg.dll` (2,560 bytes) and `ltcg.pdb`, `dead.dll` (3,072 bytes) and `dead.pdb`: `ltcg.c`
  and `dead.c` built by `build.sh` with MSVC 14.50
  (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime
  (`cl /O2 /GL /GS- /Z7 /TC`,
  `link /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /LTCG /OPT:REF /OPT:ICF /INCREMENTAL:NO /Brepro`),
  from `/tmp/zword-fixtures/msvc_ltcg`.
- `skip(int ignored, enum level l, enum pace p)` never reads `ignored`. Link-time code
  generation keeps the standard positions (`l` in edx, `p` in r8d) and the code reads only
  those two registers; the PDB lists the parameters' records in another order than their positions.
  `use_skip` calls `skip(0, LEVEL_MID, PACE_FAST)` and `skip(7, LEVEL_TOP, PACE_SLOW)`.
- `dead.c`: `dead_first`, `dead_middle` and `dead_last` each have one dead parameter (an
  `int`, first, in the middle, last) besides an `enum tier t` and an `enum gait g`;
  `dead_same(int a, int unused, int c)` has one type for all three. Every live parameter
  arrives in its position's register (rcx, rdx, r8) and leaves it before a call, so none
  has a register for the whole function. The PDB lists the dead parameter's record last.
  `use_first`, `use_middle`, `use_last` and `use_same` call each twice.
