# frame_stores

`stores.cpp` built by `build.sh` as `stores.dll` with MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and as `stores.so` with g++ 13.3.0 (`-O1`).
`handler.so` is `handler.cpp` by the same g++ (`-O2`).
Synthetic names only; never run. SHA-256:

| File | SHA-256 |
|---|---|
| `stores.dll` | `eff0107d559d1b0956d9d1a609002691c7239c497a4ef9d9c6ce70c1793ed48d` |
| `stores.so` | `e20c984b70a78e0036c850afa0ec6474e60624aa19b0ed24a8c8b952de77025d` |
| `handler.so` | `6e5ed8168b9b939bd7d6e398b0dc519ed3601bb6a82843fd6b9198aa3a05af08` |

Stores at unknown places of arrays of the frame, and stores through the address of the return
address (g++: of the saved frame pointer) taken apart and put together again. Stores through a
pointer from a parameter, with an index a call made from an array of the frame.
In `handler.cpp`, stores through the saved frame
pointer's address, kept in the frame by the body for its handler or by the handler for the body.
