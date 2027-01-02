# unset_arguments

`unset.cpp` built by `build.sh` as `unset_o1.dll` (`/O1`) and `unset_o2.dll` (`/O2`) with MSVC 14.50
(cl.exe 19.50.35741, x64) under Wine with msvc-wine, and `unset_sysv.cpp` as `unset.so` with g++ 14
(`-O2`). Synthetic names only; never run.

`grab`, `seize`, `grab_as`, `poke`, `emit`, `tell`, `tell_at`, `both`, `leave`, `merged`, `lone`, `tag_on` and `third` jump through a pointer
with some argument registers as their caller left them. What the calls of each show:

| Function | Parameters | Registers a call leaves unset |
|---|---|---|
| `grab` | 1 | `twice`: all but the first |
| `seize` | 1 | `seize_twice`: all but the first; `pass_left` has a value of its own left in RDX |
| `grab_as` | 2 | `twice_as`: all but the first two |
| `poke` | 0 | `poke_twice`, after a call whose RAX is read: all |
| `emit` | 1, in XMM0 | `emit_measured`: all but XMM0, which the call before returned |
| `tell` | 1, in XMM0 | `tell_twice`, after a call whose RAX is read: all but XMM0 |
| `tell_at` | 2, the second in XMM1 | `tell_at_twice`, as `tell_twice`: RDX, R8, R9 and the XMM registers but XMM1 |
| `both` (System V) | 2 | `both_twice`: all but the first two |
| `leave` | 1 | none for RCX: the call before it in `stop_or_leave` does not return |
| `merged` | 0 or 1 | `merged_twice`: RCX too, but `merged_with` sets it for the call |
| `lone` | 1 | none |
| `tag_on` | 3, the second a class without members | RDX is a byte of the frame, R8 is set: R9 |
| `third` (System V) | 3 | `pass_half`: all but the first three; RDX holds the second half of a result |
