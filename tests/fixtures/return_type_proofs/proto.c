/* A prototyped import's double result left in XMM0 for the return, with
   nothing in RAX. */
#include <math.h>
#include <stdlib.h>
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif
static int counter;
static double gd;
EXPORT int get_counter(void) { return counter + (int)gd; }
/* double: strtod's result returned, a store after the call. */
EXPORT double d_strtod(const char *s) { double r = strtod(s, 0); counter = 3; return r; }
/* double: atof's result returned, an increment after the call. */
EXPORT double d_atof(const char *s) { double r = atof(s); counter++; return r; }
/* double: pow's result returned. */
EXPORT double d_pow(double a, double b) { double r = pow(a, b); counter = 1; return r; }
/* float: strtof's result returned. */
EXPORT float f_strtof(const char *s) { float r = strtof(s, 0); counter = 2; return r; }
/* void: strtod's result stored. */
EXPORT void v_strtod(const char *s) { gd = strtod(s, 0); counter = 4; }
/* void: strtod called for nothing (errno). */
EXPORT void v_strtod2(const char *s) { (void)strtod(s, 0); counter = 5; }
