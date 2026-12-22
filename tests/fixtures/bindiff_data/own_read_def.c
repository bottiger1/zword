/* own_read_def.c: the definitions for own_read.c. */
int o_f(int x) { return x * 7 + 1; }
int o_g(int x) { return x * 7 + 2; }
int o_n = 5;
int o_m = 6;
void *volatile kept;
__attribute__((visibility("hidden"))) void sink(int a, int b, int c, int d, int e, int f, void *p) { kept = p; }
