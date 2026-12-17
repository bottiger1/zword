# msvc_fh3_static

Synthetic names only, nothing from the reference images.

- `fh3s.dll` (sha256 `9f2d32e70a130c212710bc2a6c60976c9eb4d3409f692ed71699699655c7706a`, 103,424 bytes):
  `fh3s.cpp` built by `build.sh` with MSVC 14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine
  (`cl /nologo /O2 /EHs /MT /LD /GS /d2FH4- /Brepro`), no PDB; two builds give the same bytes.
  `/MT` links the runtime in, so the FH3 handler is the static `__CxxFrameHandler3` from
  `libvcruntime.lib` (at 0x1800022e8, its file offset 0x16e8), and `/GS` puts the cookie-checking
  `__GSHandlerCheck_EH` (0x1800010d0) in front of it for a function with a stack buffer.
- Exports: `catch_fault` (0x180001030, a `catch (const Fault &)`; its row names the handler) and
  `catch_with_buffer` (0x180001060, a 64-byte buffer and a `catch (...)`; its row names the
  cookie wrapper).
