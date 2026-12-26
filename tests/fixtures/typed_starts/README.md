# typed_starts

`starts.cpp` built by `build.sh`: `starts.dll` with `starts.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `starts.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `starts.dll` | `6c99800dac9748610d4a2636c7fd55c7304aa692f9c1d3305665107db9cc4dae` |
| `starts.pdb` | `e320588e5f97e8386efe0cd37faf22e1546a979c2ecb7470e350844806b2981a` |
| `starts.so` | `fe2b950449fd7006034e3a829cbce762bb06b2ce4a6a998c6824b4d5bd3417fb` |

Objects given to a reference parameter whose address is also that of a member, of a class derived
from them, or the result of a call that returns a reference, and other types at such an address.
Parameters that are references, members that a class hides or has from two bases, and a function
with an overload for the derived class.
Read by the test `an_object_at_the_start_of_a_place_is_given_by_name`.
