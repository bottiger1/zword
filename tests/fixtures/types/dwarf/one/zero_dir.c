/* zero_dir_text, with two/zero_dir.c: two files of one basename; this one,
 * built without -g, has the kept static step, at 0. */
static volatile int bias = 3;
static __attribute__((noipa)) int step(int x) { return x * 3 + bias; }
void _start(void) { volatile int r = step(2); (void)r; for (;;) {} }
