/* A void function whose last call becomes a jump to a leaf nothing calls:
   the leaf's code, taken into the graph, sets RAX or XMM0 for its own return. */
#define EXPORT __declspec(dllexport)
#define NOINLINE __declspec(noinline)
int counter;
double gd, gd2;
static NOINLINE int geti(int *p) { *p += 3; return *p * 2; }
static NOINLINE double half(double x) { gd2 = x; return x * 0.5 + gd; }
EXPORT void vi(int *p) { counter++; geti(p); }
EXPORT void vt(double x) { counter++; half(x); }
int _fltused = 0x9875;
