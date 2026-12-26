# msvc_fh4_cleanups

Synthetic names only.

- `cleanups.dll` (sha256 `e2c43bb1a0371e99ecf12103e0e84ddd6069fe5c599c6c6a1d43901c3a8f5101`, 116,736 bytes):
  `cleanups.cpp` built by `build.sh` with MSVC 14.50 (cl.exe 19.50.35741, x64) under Wine with
  msvc-wine (`cl /nologo /O2 /EHs /MT /LD /GS- /Brepro`), no PDB. `/MT` links the runtime in, so the
  FH4 handler is the static `__CxxFrameHandler4`, which only the handler data of its owners
  identifies.
- `cleanup_only` and `cleanup_switch` have a destructor to run and no `catch`: every byte of their
  code is reached without an exception, but for the jump table behind the code of the second.
  `caught` has a `catch`, whose funclet names code of the function that nothing else reaches.
