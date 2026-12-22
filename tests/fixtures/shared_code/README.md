# shared_code

`build.sh` builds `shared.c` and `calls.c` into `shared.dll` (MSVC 14.50,
`/O2 /GS- /MD`) and `shared.so` (GCC 13, `-O2`, stripped).

Each function says what it is about: code that several paths of the source
share, and what must keep it apart.
