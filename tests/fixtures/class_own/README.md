# class_own

`own.cpp` built by `build.sh`: `own.so` by g++ 13.3.0 (`-O2`), stripped, and `own.dll` by MSVC 14.50
(cl.exe 19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only;
neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `own.dll` | `930d95da2001efb0a0a543f47fc9967decda5756b6b134688f67ad41483ec662` |
| `own.so` | `166961b379fd543afb9dcdd8723fd59a9d56e86b29bb3c87a06995d03ff239ae` |

Functions outside every table that set an object up, whose class is known from the table they store.
Read by the test `members_only_the_shown_function_accesses_are_fields`.
