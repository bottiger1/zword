# low_words

`low.cpp` built by `build.sh` with MSVC 14.50 (`/O1`, `/O2`, x64, under Wine with msvc-wine) and
g++ 13 (`-O1`, `-O2`), no runtime and no debug information. Synthetic names only; never run.

Parameters of 32 bits the code adds as whole registers or hands on, and parameters of 64 bits of
which it uses the low half in the same way beside a use of the rest. SHA-256:

| File | SHA-256 |
|---|---|
| `low_o1.dll` | `bed573c4c362e60bd8f01163f556825eaa312897cbafa8c5cd4b80f9b5ab5e1f` |
| `low_o2.dll` | `982c62491e1d274b3f220a61df604b189e831d4a88e9639da2282a7c829304fc` |
| `low_o1.so` | `e1dbf466534f648be80e130cca0c86b93cc0558947c3cabfd2d7a43643b7ba4d` |
| `low_o2.so` | `20a12f96ffa5aaf3d945588643b10954790b48b7dd1cd4fa75cf9259f5de0999` |
