/* The imports of plt_pair.c. */
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport)
#else
#define EXPORT
#endif
EXPORT int x_a(int v) { return v * 3; }
EXPORT int x_b(int v) { return v - 5; }
EXPORT int x_c(int v) { return v ^ 7; }
