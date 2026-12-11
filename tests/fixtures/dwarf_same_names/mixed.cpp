// A unit that defines the int Pick<64> and only declares Pick<64u>: GCC
// names the declaration `Pick<64>` too, so `Mixed::u` names by a
// declaration a name the unit also defines, and means the other type.
#include "pick.h"
template struct Pick<64>;
struct Mixed {
    Pick<64> *i;
    Pick<64u> *u;
    long tag;
};
extern "C" __attribute__((visibility("default"))) long mixed(Mixed *m) { return m->tag + m->i->x; }
