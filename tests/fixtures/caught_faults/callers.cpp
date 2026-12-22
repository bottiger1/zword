// One caller for each function of faults.cpp. Built by build.sh; see README.md.
#include "faults.h"
API int report(int value) {
    last = value;
    return value * 3;
}
#define CALLER(name)                                                                                                   \
    API int use_##name(volatile char *place) {                                                                         \
        if (place)                                                                                                     \
            name(place);                                                                                               \
        return report(last + 1);                                                                                       \
    }
CALLER(fill)
CALLER(fill_forward)
CALLER(spin)
