// The first unit: Pick<64u> alone.
#include "pick.h"
template struct Pick<64u>;
extern "C" __attribute__((visibility("default"))) long first(Pick<64u> *p) { return p->x; }
