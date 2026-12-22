#include "clobbers.h"
#define CALLER(name) EXPORT num to_##name(num a, num b) { return name(a + 1, b * 3) + 1; }
EACH(CALLER)
