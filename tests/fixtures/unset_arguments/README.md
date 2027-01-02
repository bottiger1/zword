# unset_arguments

`unset.cpp` built by `build.sh` with MSVC 14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine: `unset_o1.dll` (`/O1`)
and `unset_o2.dll` (`/O2`) with `/OPT:NOICF`, `folded.dll` (`/O2`) with `/OPT:ICF`. Synthetic names only; never run.

Each function below jumps through a pointer with some argument registers as its caller left them. What its calls show:

| Function | Parameters | Registers a call leaves unset |
|---|---|---|
| `grab` | 1 | `twice`: all but the first |
| `seize` | 1 | `seize_twice`: all but the first; `pass_left` has a value of its own left in RDX |
| `grab_as` | 2 | `twice_as`: all but the first two |
| `poke` | 0 | `poke_twice`, after a call whose RAX is read: all |
| `emit` | 1, in XMM0 | `emit_measured`: all but XMM0, which the call before returned |
| `tell` | 1, in XMM0 | `tell_twice`, after a call whose RAX is read: all but XMM0 |
| `tell_at` | 2, the second in XMM1 | `tell_at_twice`, as `tell_twice`: RDX, R8, R9 and the XMM registers but XMM1 |
| `leave` | 1 | none for RCX: the call before it in `stop_or_leave` does not return |
| `lone` | 1 | none |
| `tag_on` | 3, the second a class without members | RDX is a byte of the frame, R8 is set: R9 |
| `halt` and `drop` | 1 and 2, the same code | `halt_twice`: all but the first. In `folded.dll` both are one function |

The classes at the end give the image its deleting destructors: nine groups of four equal ones, a base and the three classes derived from it. `folded.dll`
has no two equal ones.
