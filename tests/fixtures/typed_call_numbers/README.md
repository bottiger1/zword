# typed_call_numbers

`numbers.cpp` built by `build.sh`: `numbers.dll` with `numbers.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `numbers.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `numbers.dll` | `56e269a2886ea9b47bebc86276da8bece2dfd19c29447fed60475d2e323ded48` |
| `numbers.pdb` | `5e54381e840fda7fb05881cfca7def1a30327f9deaaacee5bae138e22a0ffabf` |
| `numbers.so` | `53919c73fac56589764881f0c229ad593cdd704448b9cedb5653caa7e433136b` |

What `float` and `double` functions return, stored in members and handed to other functions; its bits
read alone, and a vector. Read by `tests/typed_call_numbers.rs`.
