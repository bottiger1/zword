// Built without debug information: U<1> only.
#include "kinds.h"

template struct U<1>;

static U<1> ui;

extern "C" __attribute__((visibility("default"))) long entry_int(int i) { return ui.g() + i; }
