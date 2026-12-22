#include "order.h"
extern volatile int seen;
volatile int seen;
API int probe(int x) { return seen + x; }
API void sink(int x) { seen = x; }
