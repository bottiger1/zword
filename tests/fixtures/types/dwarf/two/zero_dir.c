/* See one/zero_dir.c; built with -g. A static step of another prototype
 * that nothing uses: --gc-sections removes it. */
static long bias = 9;
static __attribute__((noinline, used)) long step(long a, long b) { return a * 5 + b + bias; }
