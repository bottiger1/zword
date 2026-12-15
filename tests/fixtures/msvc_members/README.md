# msvc_members

Synthetic names only, nothing from the reference images.

- `members.dll` (3,584 bytes) and `members.pdb`: `members.cpp` built by `build.sh` with MSVC 14.50
  (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime
  (`cl /O2 /GS- /EHs-c- /Z7`, `link /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /Brepro`),
  from `/tmp/zword-fixtures/msvc_members`. Two builds give the same code; the PDB and the four
  bytes of the DLL's debug stamp that hash it differ.
- `Grid` has member functions (`add_cell`: `this`, a `long long` and a `float`; `corner`: a
  `Point` returned through a hidden pointer after `this`; `sum`: variadic), a static member
  (`clamp_count`) and the copy and move assignments the export defines (`operator=`). `grow`
  calls `operator new[]` and `operator delete[]`, which the file defines. `make_wide` returns a
  24-byte `Wide` through a hidden pointer in RCX; `make_pair` returns an 8-byte `Pair` in RAX.
