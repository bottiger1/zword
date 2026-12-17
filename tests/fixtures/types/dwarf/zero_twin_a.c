/* zero_twin_text, with zero_twin_b.c: two static functions named pick, the
 * kept one at 0 and a removed one GNU ld also gives address 0. */
static __attribute__((noipa)) int pick(int x) { return x * 7 + 1; }
void _start(void) { volatile int r = pick(2); (void)r; for (;;) {} }
