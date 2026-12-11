/* user code that copies library functions with its own state.
 * my_next/my_seed are the library's code byte for byte, on other variables:
 * they share no state with lib_next/lib_seed. */
#include <stdio.h>
int lib_next(void); int lib_seed(void); int lib_tab(int); int lib_wrap(int);
static int my_counter;
static int my_seed_v = 7;
static const int my_table[4] = {11, 22, 33, 44};
__declspec(noinline) int my_next(void) { return ++my_counter * 3; }
__declspec(noinline) int my_seed(void) { my_seed_v = my_seed_v * 1103515245 + 12345; return (my_seed_v >> 8) & 0x7fff; }
__declspec(noinline) int my_tab(int i) { return my_table[i & 3] * 5; }
__declspec(noinline) int my_helper(int x) { return x * 9 + my_counter; }
__declspec(noinline) int my_wrap(int x) { return my_helper(x) + 1; }
int main(int argc, char **argv) {
    int s = 0;
    for (int i = 0; i < argc + 3; i++) s += lib_next() + my_next() + lib_seed() + my_seed() + lib_tab(i) + my_tab(i) + lib_wrap(i) + my_wrap(i);
    printf("%d\n", s);
    return s & 1;
}
