# low_words

`low.cpp` built by `build.sh` with MSVC 14.50 (`/O1`, `/O2`, x64, under Wine with msvc-wine) and
g++ 13 (`-O1`, `-O2`), no runtime and no debug information. Synthetic names only; never run.

Parameters of 32 bits the code adds as whole registers or hands on, and parameters of 64 bits of
which it uses the low half in the same way beside a use of the rest; three shorter than 32 bits. SHA-256:

| File | SHA-256 |
|---|---|
| `low_o1.dll` | `ece3a4bea54f205f41ff37044ea0eafa636a530fbff4b3cb32a65314ae552ae0` |
| `low_o2.dll` | `05b9e9a8ac0c8a13f6b79e5c6975ab9596de15366adf6176da7710ab8d0aacff` |
| `low_o1.so` | `fdc5edec01fcad5bc770169ab476072c78f4df236c517b2178d0ade2eafbb66d` |
| `low_o2.so` | `07206d892d035b71f6ce798502f6c81c6be7b1b01f798e07a6ec36e704db53ec` |
