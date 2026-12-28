# frame_stores

`stores.cpp` built by `build.sh` as `stores.dll` with MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and as `stores.so` with g++ 13.3.0 (`-O1`).
Synthetic names only; never run. SHA-256:

| File | SHA-256 |
|---|---|
| `stores.dll` | `1f317b597a0f72c63c154e313300f75d0b0d006864dc2cb51976d6bec2436203` |
| `stores.so` | `e0d63a3024c5fbeb4a32de036831267dd564859c0b297ca977c541b980afa975` |

Stores at unknown places of arrays of the frame, and stores through the address of the return
address (g++: of the saved frame pointer) taken apart and put together again.
