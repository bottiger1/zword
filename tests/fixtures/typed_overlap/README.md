# typed_overlap

`overlap.cpp` and `copies.asm` built by `build.sh`: `overlap.dll` with `overlap.pdb` by MSVC 14.50
(cl.exe and ml64.exe, x64, `/O2`) under Wine with msvc-wine, without the C runtime. Synthetic code
only; never run. SHA-256:

| File | SHA-256 |
|---|---|
| `overlap.dll` | `5ef16a34f0a77d1cb0382a6bb05f957b949a9833f50e8a80cf7b1b67c34f29a7` |
| `overlap.pdb` | `3d3b43b51f625cbc9f51ddb6660f48978af81c8c1bc30f595067544cc61ccc82` |

The run-time library has one body for `memcpy` and `memmove`: a procedure `memcpy`, and a public
symbol `memmove` at the same address. Read by the test
`the_body_memcpy_shares_with_memmove_may_be_given_ranges_that_overlap`.
