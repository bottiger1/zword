# typed_lanes

`lanes.cpp` built by `build.sh`: `lanes.dll` with `lanes.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `lanes.so` by g++ 13.3.0 (`-O2 -g`).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `lanes.dll` | `1aefbae0e089adc05a38e5d54169fb03b46384db88c767cf52ecf8c7870759e3` |
| `lanes.pdb` | `c49e6e79ffbf5be3cc89d58f33cec07a82f903fa7062c5538211a06056f21c13` |
| `lanes.so` | `234fac110799d63fa5765ad34fe9fc903f1dc33e9b82f690afbffe307ba21f6b` |

A `float` or `double` in the low lane of its register, moved as a number and as bits. Read by the
test `a_float_lane_is_the_parameter`.
