#include "clobbers.h"

/* With GCC's large code model `chain` calls `note` through a register that
 * holds its address: the compiler still sees that nothing is lost. */
extern volatile num seen;
static NOINLINE void note() { seen = 3; }
static NOINLINE void chain() { note(); seen = 6; }
extern "C" NOINLINE num over_address(num a, num b) {
    chain();
    return two(5, b) + 1;
}
