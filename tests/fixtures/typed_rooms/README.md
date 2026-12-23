# typed_rooms

`rooms.cpp` built by `build.sh`: `rooms.dll` with `rooms.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime; `rooms.so` by g++ 13.3.0 (`-O2`) with its DWARF;
`rooms_lines.so` (`-O2`) and `rooms_lines0.so` (`-O0`) with `-g1`, whose functions have no types. Synthetic
names only; none is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `rooms.dll` | `f5f588e7f7e25d5eedf28967c7efc08fe3e1b2915deb45c5189ea3797b183591` |
| `rooms.pdb` | `013b1600434edfb013d89060597adee8496709b775e49ef04d0c92076f6bdac2` |
| `rooms.so` | `5dc78a4a7ab90321780b89091690a234576b02e744e2e83316f1088b8a05a261` |
| `rooms_lines.so` | `2e426166475588d4ec8dbf8b9f1c827eab44ff7ad91d27ef21f628ede16d4d32` |
| `rooms_lines0.so` | `caaa60944abc06cea228224604a60bf22cb544795a14e9194824ab93e1bdff9f` |

Calls whose types say less than the code uses: a header at the front of a larger object, a constructor
that runs for a base, and arguments a callee hands on to code its prototype says nothing about. Read by
the tests `a_frame_object_is_as_large_as_its_callees_use` and `an_argument_a_callee_hands_on_stays`.
