/* zero_global_text, with zero_global_dead.cpp; built without -g. The kept
 * global function fetch, at 0. */
__attribute__((noinline)) int fetch(int x) { return x + 1; }
void _start(void) { volatile int r = fetch(2); (void)r; for (;;) {} }
