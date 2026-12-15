# entry_merge

Synthetic names only, nothing from the reference images.

Built by `build.sh`:

- `merge.dll` (sha256 `656ed618e588bed3ea48793c194b5aae64f2d48e0972f53ef5e485a0858794fc`):
  `merge.s` assembled and linked by zig 0.17.1 (`zig cc -target x86_64-windows-gnu -shared`).
  `is_five`, `one` and `pick` write AL only and return RAX; `low_byte` writes R11B and stores
  R11; `arg_merge` and `saved_merge` do the same to RCX, a parameter, and to RBX, which it
  saves and restores; `whole` stores RAX as it was entered with.
- `sysv.so` (sha256 `9f47d98dff87e8567a2c8de8eb217297093432fc1dac621360a255972f62cebe`):
  `sysv.s` assembled and linked by zig 0.17.1 (`zig cc -target x86_64-linux-gnu -shared -s`),
  `emit_line` left undefined. `ready` writes AL only and returns RAX; `gather` tests AL and
  saves XMM0 as a variadic function does, then writes AL only; `report` sets AL for a call. `mask_only` returns the entry RAX masked to its low byte, `mask_index` uses it so as an index, and `mask_r11` uses R11's low four bits as an index: each reads the entry value, nothing writes part of it. `two_masks` combines two masks of the entry RAX and stores the result; `passed_merge` and `tail_merge` mask RAX, or 1 into it and call `emit_line`, the second as a tail call.
