# sse4_blend

`blend.so` (x86-64 ELF) and `blend.dll` (x86-64 PE) are built by `build.sh`
from `blend.c`: `gcc -O2 -msse4.1` (13.3.0) and `cl /O2`. The functions call
the intrinsics of DPPS, BLENDVPS and BLENDVPD on unaligned loads. SHA-256
`6fe720e1d0817072eca2bd3261bf215a6ad83ec42b95b866e86d02a4f6a4f1f7`
(`blend.so`) and
`41d3ac130c19756e105801f1f74fc8af895879a9798b1bb3d533a9381b08c44c`
(`blend.dll`). The tests only decompile them.
