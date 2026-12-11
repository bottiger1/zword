# stack_probe

`probe.dll` (x86-64 PE) is built by `build.sh` from `probe.c` with zig
0.17.1 (`zig cc -O2 -fvisibility=hidden`, no runtime libraries, stripped).
It holds the Microsoft x64 C runtime's stack probe and stack-cookie check,
copied instruction for instruction from the runtime's assembly sources, a
near miss of the probe, and callers written in assembly in the shape MSVC
emits for a frame of a page or more. The file is never run.

| Function | Address | Code |
|---|---|---|
| `big` | 0x180001000 | `mov eax, 0x2030; call probe; sub rsp, rax`, a cookie stored at the frame's top and checked before the return |
| `big_near` | 0x18000104c | the same frame through `near_probe` |
| `probe` | 0x180001080 | the body of `__chkstk` (`chkstk.asm`) |
| `near_probe` | 0x1800010d0 | `probe` with `mov rax, [rsp+8]` in place of `mov r11, [rsp+8]`: it returns another RAX |
| `report` | 0x180001120 | the failure report the check jumps to |
| `check` | 0x180001130 | the body of `__security_check_cookie` (`amdsecgs.asm`) |
| `fill` | 0x180001150 | a callee given the frame's buffer |
| `check_other` | 0x180001240 | `check`'s body comparing another global than the cookie the load configuration names |

The load configuration directory (`_load_config_used`) names `cookie` as
the security cookie, as the MSVC runtime's does.
