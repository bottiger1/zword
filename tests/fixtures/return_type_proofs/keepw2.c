/* A prototyped import's double kept in XMM0 across a local void callee
   (mingw GCC -fipa-ra), with nothing in RAX. */
#include <stdlib.h>
#include <math.h>
#define EXPORT __declspec(dllexport)
#define NOINLINE __attribute__((noinline))
static int counter;
static NOINLINE void bump(const char *p) { counter += p[0]; }
EXPORT double w_atof(const char *s) { double r = atof(s); bump(s); return r; }
EXPORT void w_atof_v(const char *s) { (void)atof(s); bump(s); }
EXPORT double w_cos(double x, const char *s) { double r = cos(x); bump(s); return r; }
EXPORT int get(void) { return counter; }
