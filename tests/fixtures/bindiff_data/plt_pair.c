/* Two builds whose import stubs hold the same bytes and jump through the
 * slots of other imports: f calls x_a in both; g calls x_b (EDIT=1) or
 * x_c (EDIT=2), so the stub g calls sits at the same place in both
 * builds. plt_pair_lib.c gives the imports. */
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport)
#else
#define EXPORT
#endif
int x_a(int v);
int x_b(int v);
int x_c(int v);
EXPORT int f(int v) { return x_a(v) + 1; }
#if EDIT == 1
EXPORT int g(int v) { return x_b(v) + 2; }
#else
EXPORT int g(int v) { return x_c(v) + 2; }
#endif
