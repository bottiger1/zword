/* Functions without parameters: -g1 describes them as `void f(void)`. */
int g_n;
int (*g_next)(void);
__attribute__((noinline)) int lone(void) { return g_next() + g_n; }
int passed_on(void) { return lone(); }
int twice(void) { return lone() * 2; }
double rate(void) { return g_n * 0.5; }
void cleared(void) { g_n = 0; }
