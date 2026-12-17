/* zero_local_text and zero_local_data, with zero_local_dead.c; built without
 * -g. The kept statics scale and tally, which the linker places at 0. */
static volatile int tally = 3;
static __attribute__((noipa)) int scale(int x) { return x * 3 + tally; }
void _start(void) { volatile int r = scale(2); (void)r; for (;;) {} }
