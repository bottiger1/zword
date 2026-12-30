// The start of halves.cpp and its `low`, for order.cpp.
#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
typedef unsigned long long size;
#else
#define EX extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline, noclone, noipa))
typedef unsigned long size;
#endif
extern "C" void *memcpy(void *, const void *, size);
#ifdef _MSC_VER
#pragma intrinsic(memcpy)
#endif

static inline float low(double value) {
    float half;
    memcpy(&half, &value, 4);
    return half;
}
