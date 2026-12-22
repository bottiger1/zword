// Pointers given to references, and references given back. See README.md.
#pragma once
#include <stdint.h>
#ifdef _MSC_VER
#define API extern "C" __declspec(noinline)
#else
#define API extern "C" __attribute__((noipa))
#endif

struct Item { int kind; float size; Item *next; int64_t parts[4]; };
struct Pair { Item first, second; };

API int64_t total(const Item &item, int64_t n);
API void settle(Item *item);
