/* Hidden variables read in the same unit, for the local-dynamic model. */
#define V __attribute__((visibility("hidden")))
#include "tls_def.c"
#include "tls_use.c"
