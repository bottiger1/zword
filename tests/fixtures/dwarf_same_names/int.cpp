// The second unit: Pick<64> alone, stored as the second `Pick<64>`.
#include "pick.h"
template struct Pick<64>;
extern "C" __attribute__((visibility("default"))) long second(Pick<64> *p) { return p->x; }
long solo_sum(Solo *s) { return s->a + s->b; }
