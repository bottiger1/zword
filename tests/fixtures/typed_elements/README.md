# typed_elements

`elements.cpp` built by `build.sh`: `elements.dll` with `elements.pdb` by MSVC 14.50 (cl.exe
19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C runtime, and `elements.so` by
g++ 13.3.0 (`-O2 -g -fno-strict-aliasing`). Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `elements.dll` | `edfe4649fe6072618800927ae2eb52268e319569d3e80daf6e6bc6ff86ca70ac` |
| `elements.pdb` | `2cd8bb32ba6d8bbc1fd19298146e613dfbb5841d53ccea32e440dfb6fca5b308` |
| `elements.so` | `bc1210c10d686449f435d7aaa7124742dc9a48c060ef7eeb4d55c6b4a40b924e` |

Pointer parameters the code reads and writes by another element than their type names: a byte or
two bytes of an enum, of a wider integer, of a `double`, of a pointer or of a structure, beside
a parameter nobody reads, in functions that return a structure in memory, and under a condition.
