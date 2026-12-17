/* A freestanding image linked with --gc-sections and its code (zero_gc_text)
 * or its data (zero_gc_data) at address 0. GNU ld writes 0 for the address
 * of each removed function and variable (dropped_*): only the kept ones
 * (kept_*) are at 0. */
int kept_total = 5;
int dropped_total = 7;
__attribute__((noinline)) int kept_mix(int x) { return x * 3 + kept_total; }
void _start(void) { volatile int r = kept_mix(2); (void)r; for (;;) {} }
__attribute__((noinline)) long dropped_mix(long a, long b) { return a * 5 + b + dropped_total; }
__attribute__((noinline)) int dropped_step(int x) { return x - 9; }
