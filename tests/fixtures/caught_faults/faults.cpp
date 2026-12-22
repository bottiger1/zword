// Functions that make no call and whose loops have no end. Built by build.sh; see README.md.
#include "faults.h"
volatile int last;

// Returns: the loop runs into memory that is not there, and the fault is caught.
int fill(volatile char *place) {
#ifdef _MSC_VER
    __try {
        for (;;)
            *place++ = 1;
    } __except (1) {
        last = 7;
    }
#else
    try {
        for (;;)
            *place++ = 1;
    } catch (...) {
        last = 7;
    }
#endif
    return last + 5;
}
// Returns as well: it ends in a jump to `fill`.
int fill_forward(volatile char *place) {
    last = 3;
    return fill(place);
}
// Never returns to its caller: nothing here catches the fault.
void spin(volatile char *place) {
    for (;;)
        *place = 1;
}
