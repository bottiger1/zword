# typed_tested

`tested.cpp` built by `build.sh`: `tested.dll` with `tested.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O1`) under Wine with msvc-wine, without the C runtime, and `tested.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `tested.dll` | `18f8b9c874f90a2fa8627b141bd2bfbbbe19a2763b9d0f0df9c245d8ea151e87` |
| `tested.pdb` | `36b8e870805bfc1f67cc01fe17fda34e65f20a85713998f4236a92ae03985da3` |
| `tested.so` | `593438bb781625cade2e0527406079fd162caa449bcc9697713a1fb1a91f4bff` |

Loads and divisions made only to test something, where the ways of the test differ in an argument alone that the
callee does not read. Read by the test `an_access_made_only_for_a_test_stays`. The last four functions have a call with a
`float` that nothing runs, beside others that run: `a_call_nothing_makes_needs_no_number`.
