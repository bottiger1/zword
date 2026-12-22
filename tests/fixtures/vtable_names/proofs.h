#define NOINLINE __attribute__((noinline))
#define API extern "C" __attribute__((visibility("default"))) NOINLINE
extern "C" void note(void *object); // note.cpp
