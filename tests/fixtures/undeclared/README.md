# undeclared

Built by `build.sh`:

- `frag.dll` (sha256 `747709f725116a2d2fc86c87fb8b738aa5c70785adefff183c9b97c5e93b9234`):
  `frag.s` assembled and linked by zig 0.17.1 (`zig cc -target x86_64-windows-gnu -shared`).
  `parent` jumps to `piece`, whose unwind data is chained to `parent`'s (written by hand in
  `.xdata`/`.pdata`): `piece` reads the RBX `parent` set. `capture` stores the caller's RBX and
  RBP, which no parameter carries. `plain` reads only its parameter. `frame` stores the
  address just above its return address. `flagged` branches on the carry flag it was entered
  with; `compared` sets the flags it branches on.
- `cold.so` (sha256 `cda9447c0981c1d9d485f92fe6da31ad07b20ce8ff53c0a73867c769accea27e`):
  `cold.cpp` built by g++ 13.3 (`g++ -O2 -fPIC -shared`, `step` left undefined). GCC moves
  the landing pad's cleanup of `run_steps` to the cold part `run_steps.cold`, which reads the
  RBP `run_steps` set.
