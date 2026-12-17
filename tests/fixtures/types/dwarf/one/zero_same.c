/* zero_same_text, with two/zero_same.c: two files of one basename, each with
 * a static function named pick; this one's is kept, at 0. */
static __attribute__((noipa)) int pick(int x) { return x * 7 + 1; }
void _start(void) { volatile int r = pick(2); (void)r; for (;;) {} }
