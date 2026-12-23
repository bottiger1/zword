/* The definitions behind taken.c's library names: own.dll for MSVC, part of
   the same image for gcc. */
#ifdef _MSC_VER
#define OWN __declspec(dllexport)
int _fltused = 0;
#else
#define OWN __attribute__((visibility("default"), noinline))
#endif
OWN float roundf(float x, int digits) { return x * digits; }
OWN double trunc(const double *v, double w) { return v[1] * w; }
OWN long atol(const char *text, long base) { return *text * base; }
