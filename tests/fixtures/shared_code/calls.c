#include "shared.h"
static volatile int total;
API void sink(int value) { total += value; }
API int probe(int value) { return total ^ value; }
