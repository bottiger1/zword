# received_object

`object.cpp` built by `build.sh` as `object.dll` (MSVC 14.50, cl.exe 19.50.35741, x64, `/O2`) under Wine with
msvc-wine, and as `object.so` with g++ 14 (`-O2`). Synthetic names only; never run.

Each function but `start_second` and `start_kept` calls through the table of its first parameter, which is in the
first argument register at the call. What the callee takes:

| Function | Parameters of the callee |
|---|---|
| `count` | the object |
| `twist` | the object and a number |
| `fit_one` | the object and 1 |
| `start` | none: a function pointer in a table of a C structure |
| `start_at` | a number, as `start` |
| `start_second`, `start_kept` | none; the object is the second parameter |
