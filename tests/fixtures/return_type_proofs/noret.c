/* Functions that never return, whatever type their source declares. */
#include <stdlib.h>
#define EXPORT __attribute__((visibility("default")))
EXPORT int n_int(int x) { if (x) exit(x); abort(); }
EXPORT void n_void(int x) { if (x) exit(x); abort(); }
EXPORT double n_dbl(int x) { exit(x + 1); }
