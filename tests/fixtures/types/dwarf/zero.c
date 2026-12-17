/* A freestanding image linked with its code (zero_text) or its data
 * (zero_data) at address 0: entries at 0 there are real. */
__attribute__((noinline)) int first_mix(int x, int y) { return x * 3 + y; }
__attribute__((noinline)) int second_mix(int x) { return first_mix(x, 2) + 2; }
int first_count = 5;
int second_count = 6;
void _start(void) { for (;;) second_mix(first_count + second_count); }
