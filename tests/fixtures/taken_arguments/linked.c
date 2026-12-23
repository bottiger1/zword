/* MSVC only: calls of own.c's functions without `__declspec(dllimport)`.
   Each goes to a function of the linker's that is only `jmp [import slot]`. */
#define EX __declspec(dllexport)
float roundf(float x, int digits);
double trunc(const double *v, double w);
long atol(const char *text, long base);
EX float linked_roundf(float x, int d) { return roundf(x + 1.0f, d * 2) + 1.0f; }
EX double linked_trunc(const double *v, double w) { return trunc(v + 4, w * 2.0) + 1.0; }
EX long linked_atol(const char *text, long base) { return atol(text + 1, base * 2) + 1; }
