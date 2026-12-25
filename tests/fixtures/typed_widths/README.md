# typed_widths

`widths.cpp` built by `build.sh`: `widths.dll` with `widths.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O1`) under Wine with msvc-wine, without the C runtime, and `widths.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `widths.dll` | `f141f026cb6a765506ae806d33122bb44886561e443847bdd6e6348e2c19e100` |
| `widths.pdb` | `43f855f3ece7e0b489bfd2c641b09ea38ff270fbbdf478072fbae5eb40174d63` |
| `widths.so` | `d0cf0ab6f1773896434b07ae6a05881c5f5eeb2a03cebace6ec99176b91870c0` |

A `switch` on the low byte of a value, returned addresses with an index of 32 bits that may be
negative, an element written after the loop's counter went on, and members of a returned reference.
Read by the test `a_width_that_decides_a_value_stays`.
