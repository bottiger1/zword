# undeclared

Built by `build.sh`:

- `frag.dll` (sha256 `39f2eaa51ef8a035463c82ff3f7fac4373e8336480d034c63651a35d5ee91940`):
  `frag.s` assembled and linked by zig 0.17.1 (`zig cc -target x86_64-windows-gnu -shared`).
  `parent` jumps to `piece`, whose unwind data is chained to `parent`'s (written by hand in
  `.xdata`/`.pdata`): `piece` reads the RBX `parent` set. `capture` stores the caller's RBX and
  RBP, which no parameter carries. `plain` reads only its parameter. `frame` stores the
  address just above its return address. `flagged` branches on the carry flag it was entered
  with; `compared` sets the flags it branches on. `zero_fill` fills bytes with `rep stosb` in
  the direction it was entered with; `zero_fill_cld` clears the direction flag first. `backward` and `forward` set the direction flag and jump to a piece chained to them: `backward`'s fills bytes with `rep stosb` in the direction `backward` left, `forward`'s clears the flag first.
- `cold.so` (sha256 `cda9447c0981c1d9d485f92fe6da31ad07b20ce8ff53c0a73867c769accea27e`):
  `cold.cpp` built by g++ 13.3 (`g++ -O2 -fPIC -shared`, `step` left undefined). GCC moves
  the landing pad's cleanup of `run_steps` to the cold part `run_steps.cold`, which reads the
  RBP `run_steps` set.
