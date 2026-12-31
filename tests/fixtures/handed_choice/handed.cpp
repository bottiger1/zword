// A value chosen from two that one statement right behind it reads.
// `./build.sh gcc` and `./build.sh msvc`.
#if defined(_MSC_VER)
#define EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)
extern "C" int _fltused = 0;
#else
#define EXPORT extern "C" __attribute__((visibility("default"), noinline))
#define DATA extern "C" __attribute__((visibility("default")))
#endif

struct Entity { unsigned handle; int index; Entity *next; float speed; };
typedef int (*Get)(int);
typedef void (*Take)(int);
DATA Get give = 0;
DATA Take take = 0;

// The index: no handle names the last element.
EXPORT int element(const int *table, const unsigned *handle) {
    unsigned chosen = *handle == 0xffffffff ? 0x1fff : *handle & 0xffff;
    return table[chosen];
}
EXPORT int set_element(int *table, const unsigned *handle, int value) {
    table[*handle == 0xffffffff ? 0x1fff : *handle & 0xffff] = value;
    return value + 1;
}
// The whole of an argument.
EXPORT int take_one(const Entity *one, int number) {
    take(number > 3 ? one->index : 7);
    return number + 1;
}
// The other argument is what a call gives: it may write what the choice reads.
EXPORT int beside_call(Entity *one) {
    int chosen = one->index > 3 ? one->next->index : 7;
    return give(give(5)) + chosen;
}
// Read twice.
EXPORT int twice(const int *table, const unsigned *handle) {
    unsigned at = *handle == 0xffffffff ? 0x1fff : *handle & 0xffff;
    return table[at] * 3 + table[at ^ 1];
}
// Behind a store that may change what the choice reads.
EXPORT int behind_store(int *table, unsigned *handle, int *out) {
    unsigned at = *handle == 0xffffffff ? 0x1fff : *handle & 0xffff;
    *out = 4;
    return table[at];
}
// An int that may be negative chosen with an unsigned one, for 64 bits.
EXPORT void signed_index(const Entity *one, long long *out) {
    *out = one->next ? (long long)one->index : (long long)one->handle;
}
