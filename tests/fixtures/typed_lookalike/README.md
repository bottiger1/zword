# typed_lookalike

`lookalike.cpp` built by `build.sh`: `lookalike.dll` with `lookalike.pdb` by MSVC 14.50 (cl.exe 19.50.35741,
x64, `/O2`) under Wine with msvc-wine, without the C runtime, and `lookalike.so` by g++ 13.3.0 (`-O2`) with
its DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `lookalike.dll` | `ad285aad40e4d775768b6c5c8c340285643b050bcfeb0cb2fe25251c432fc6e7` |
| `lookalike.pdb` | `329f9bc4e50964790756a17fbc9c54c6e2c35975e4de0f050d4fe8c4efabd2ef` |
| `lookalike.so` | `f33fab771db45c7565894aa5e59d95459ee98990a43349a1a5d698f68f71f074` |

Functions of the image that only have a library function's name (`free`, `puts`, `realloc`) and two of
variable arguments, given the low half of an XMM register as an integer or a pointer. Read by the test
`an_integer_cut_from_a_register_is_no_number`, also without the debug information.
