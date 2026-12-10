# void_returns

`void.so` (x86-64 ELF) and `void.dll` (x86-64 PE) are built by `build.sh`
from `void.cpp` with zig 0.17.1 (`zig c++ -O2`, no runtime libraries,
stripped). The build is reproducible.

| Function | ELF | PE | Its result |
|---|---|---|---|
| `first` | 0x1470 | 0x180001000 | exported (ELF); first in the code |
| `inner` | 0x1480 | 0x180001010 | returned by `middle` and by `forward`'s tail jump |
| `middle` | 0x1490 | 0x180001020 | left in the return register by `outer` |
| `outer` | 0x14b0 | 0x180001050 | overwritten by `entry` after each call |
| `forward` | 0x14d0 | 0x180001070 | overwritten by `entry` |
| `legs` | 0x14e0 | 0x180001080 | read by `count` (`add eax, 1`) |
| `entry` | 0x1500 | 0x1800010a0 | exported (ELF), the image entry (PE) |

None of the results of `inner`, `middle`, `outer` and `forward` is read:
`inner`'s reaches `entry` through `middle` and `outer`, or through
`forward`, and `entry` overwrites it. `legs` keeps its result, and so does
`inner`, which computes its result (`lea eax, [rdi + 1]`) for its return
alone.

`first` comes first because a header field names the start of the code
(an ELF segment's address, a PE image's base of code), which makes the
function there one whose address may be taken.
