#include "proofs.h"
void *volatile noted;
extern "C" __attribute__((noipa)) void note(void *object) { noted = object; }
