# typed_call_numbers

`numbers.cpp` built by `build.sh`: `numbers.dll` with `numbers.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `numbers.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `numbers.dll` | `d1f20c3056466c26ff230453636b962ed33af39f34ff131396d02ae34b3339bd` |
| `numbers.pdb` | `a557daf6143571b87a99695e5f31a290672e6f96368ace78195c41f76e25a13f` |
| `numbers.so` | `a89c30288926a0c8c8db008b4cdabe7f896a4d24ddb407c53acd2f864cf13bd7` |

What `float` and `double` functions return, stored in members and handed to other functions; its bits
read alone, and a vector. Read by `tests/typed_call_numbers.rs`.
