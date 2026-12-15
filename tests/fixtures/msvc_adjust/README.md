# msvc_adjust

Synthetic names only, nothing from the reference images.

- `adjust.dll` (4,096 bytes) and `adjust.pdb`: `adjust.cpp` built by `build.sh` with MSVC 14.50
  (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime
  (`cl /O2 /GS- /GR- /EHs-c- /Z7`, `link /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /Brepro`),
  from `/tmp/zword-fixtures/msvc_adjust`. Two builds give the same code; the PDB and the four
  bytes of the DLL's debug stamp that hash it differ.
- `Both::right_value` overrides the virtual of `Both`'s second base `Right`: its `LF_MFUNCTION`
  record has a this-adjustment of 0x10, and RCX points at the `Right` subobject.
- `splat` and `triple` are free `__vectorcall` functions returning a homogeneous vector aggregate
  (`Quad`, two `__m128`) and a homogeneous float aggregate (`Trio`, three `float`s) in XMM
  registers; `Mixer::spread` is a `__vectorcall` member returning a `Quad`. None takes a hidden
  result pointer: `a` is ECX (RDX after `this`), and so on.
