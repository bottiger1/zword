/* my_count is lib_count's code on its own zero-filled state;
 * my_wrap2 calls my_mix, a byte copy of lib_mix (identical behaviour), so it is lib_wrap2's code too. */
#include <stdio.h>
int lib_count(int); int lib_wrap2(int, int);
static int my_counter;
static int my_hist[16];
__declspec(noinline) int my_count(int x) {
    my_counter += x;
    my_hist[x & 15] += my_counter;
    return my_counter * 3 + my_hist[(x + 1) & 15] - my_hist[(x + 7) & 15];
}
__declspec(noinline) int my_mix(int x, int y) { return (x * 0x45d9f3b) ^ (y >> 3) ^ (x + y * 0x119de1f3); }
__declspec(noinline) int my_wrap2(int x, int y) { return my_mix(x + 3, y - 5) * 7 + my_mix(y, x); }
int main(int argc, char **argv) {
    int s = 0;
    for (int i = 0; i < argc + 3; i++) s += lib_count(i) + my_count(i * 2) + lib_wrap2(i, s) + my_wrap2(s, i);
    printf("%d %d\n", s, my_count(0) - lib_count(0));
    return s & 1;
}
