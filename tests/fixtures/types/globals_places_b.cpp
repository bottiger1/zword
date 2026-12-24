// A function and a variable of the names globals_places.cpp has.
#ifdef _MSC_VER
#define APART __declspec(noinline)
#else
#define APART __attribute__((noipa))
#endif
typedef int (*OfInt)(int);
APART static int handle(int v) { return v * 3; }
static int total;
APART OfInt other_handler() { return handle; }
APART int *other_total() { total++; return &total; }
