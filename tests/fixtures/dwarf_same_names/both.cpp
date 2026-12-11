// A unit that defines both, the int one first.
#include "pick.h"
template struct Pick<64>;
template struct Pick<64u>;
extern "C" __attribute__((visibility("default"))) long both_int(Pick<64> *p) { return p->x; }
extern "C" __attribute__((visibility("default"))) long both_unsigned(Pick<64u> *p) { return p->x; }
