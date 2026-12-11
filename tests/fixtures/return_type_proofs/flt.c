/* double results a call leaves in XMM0, returned as the function's own. */
#include <math.h>
#include <stdlib.h>
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#else
#define EXPORT __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
#endif
int counter;
double gd;
/* A prototyped import's double result, kept in XMM0 across a store. */
EXPORT double p_cos(double x) { double r = cos(x); counter++; return r; }
EXPORT double p_strtod(const char *s) { double r = strtod(s, 0); counter++; return r; }
EXPORT double p_atof(const char *s) { double r = atof(s); counter = 3; return r; }
/* The same, void: the call's result dropped. */
EXPORT void v_strtod(const char *s) { gd = strtod(s, 0); counter++; }
/* A local double function, result kept across a store. */
static NOINLINE double half(double x) { return x * 0.5 + gd; }
EXPORT double l_half(double x) { double r = half(x); counter++; return r; }
/* A prototyped import returning double, tail position. */
EXPORT double t_sqrt(double x) { return sqrt(x + 1.0); }
EXPORT double t_cos(double x) { return cos(x); }
/* An int function whose code ends with a double import call's result in XMM0. */
EXPORT int i_after_cos(double x) { gd = cos(x); return counter; }
/* void after a double import call, nothing else. */
EXPORT void v_cos(double x, double *out) { *out = cos(x); }
/* callers ignoring results */
EXPORT void use_flt(const char *s, double x) {
    p_cos(x); p_strtod(s); p_atof(s); l_half(x); i_after_cos(x);
}
