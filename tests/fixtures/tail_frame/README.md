# tail_frame

`tail.c` built by `build.sh` as `tail.dll` with MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`)
under Wine with msvc-wine, without the C runtime. Synthetic names only; never run.
SHA-256: `2a789348adfb111a0f2d5c822b98de62fdfe7a399e2ab3dde0fc24366d301164`.

The row at 0x180001077 of the exception directory (`objdump -p`) is a part of `place`, 0x68 bytes
below where that is entered. It ends in a jump to `settle`, which has a row and a frame of its own.
Both have their `s` at `rsp + 0x20`.
