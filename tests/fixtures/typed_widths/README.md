# typed_widths

`widths.cpp` built by `build.sh`: `widths.dll` with `widths.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O1`) under Wine with msvc-wine, without the C runtime, and `widths.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `widths.dll` | `629cd3ae050dc40311c6c61e4e11e5165759e9f811c020ecf8a7cc57df5a7016` |
| `widths.pdb` | `ec3c7ae8dbbd1c8ba74f416fd485f7136809469ae4338c26215694d7a06ca036` |
| `widths.so` | `d92b00c5b6d99290e9c3c822e724e2d9d43fe0a93e3094263edfce128db1e75f` |

A `switch` on the low byte of a value, returned addresses with an index of 32 bits that may be
negative, an element written after the loop's counter went on, and members of a returned reference.
Read by the test `a_width_that_decides_a_value_stays`.
