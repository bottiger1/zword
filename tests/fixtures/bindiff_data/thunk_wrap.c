/* Two thunks of one import: PART=1 is w, whose whole body is one jump
 * through x_a's slot (MSVC: a dllimport tail call; gcc: a hidden wrapper
 * built with -fno-plt), and PART=2 calls x_a through the linker's thunk
 * or PLT stub. EDIT=2 changes c only; EDIT=3 adds w2, a second wrapper
 * of x_a with w's bytes. The imports are plt_pair_lib.c. */
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport)
#define IMPORT __declspec(dllimport)
#define NOINLINE __declspec(noinline)
#else
#define EXPORT
#define IMPORT
#define NOINLINE __attribute__((visibility("hidden"), noinline))
#endif
#if PART == 1
IMPORT int x_a(int);
NOINLINE int w(int v) { return x_a(v); }
EXPORT int (*volatile keep)(int) = w;
#if EDIT == 3
NOINLINE int w2(int v) { return x_a(v); }
EXPORT int (*volatile keep2)(int) = w2;
#endif
#else
int x_a(int), x_b(int);
#if EDIT != 2
EXPORT int c(int v) { return x_a(v) + 1; }
#else
EXPORT int c(int v) { return x_a(v) + 2; }
#endif
EXPORT int d(int v) { return x_b(v) * 3; }
#endif
