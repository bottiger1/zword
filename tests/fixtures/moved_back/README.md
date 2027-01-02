# moved_back

`moved.cpp` built by `build.sh` as `moved_o1.dll` and `moved_o2.dll` (MSVC 14.50, x64, `/O1` and `/O2`) under Wine
with msvc-wine, and as `moved.so` with g++ 14 (`-O2`). Synthetic names only; never run.

Each exported function calls `note` and ends in a jump. The compiler keeps the parameters in registers of its own over
the call and moves them back for the jump (`mov rsi, rbp; mov rdi, rbx; jmp base`).

| Function | What the jump passes |
|---|---|
| `hands_on` | both parameters, to a function that reads both |
| `hands_on_unknown` | the first two of three, through a pointer |
| `keeps` | the first; the second only to the calls before |
| `through_table` | both, through the table of the first |
| `one_side` | both or the first, by the side of a branch |
| `divides` | all three, through the table of the first; only the third is moved away and back |
