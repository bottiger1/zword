/* One entry of lut_a.c's table, read directly. */
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport)
#define HIDDEN
#else
#define EXPORT
#define HIDDEN __attribute__((visibility("hidden")))
#endif
HIDDEN extern const unsigned char t_tab[16];
EXPORT int t_third(void) { return t_tab[3] * 2; }
