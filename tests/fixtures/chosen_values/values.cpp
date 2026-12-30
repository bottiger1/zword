// Values an `if` and its `else` choose between, where both compilers jump:
// one arm calls or reads memory. `./build.sh gcc` and `./build.sh msvc`.
#if defined(_MSC_VER)
#define EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)
extern "C" int _fltused = 0;
#else
#define EXPORT extern "C" __attribute__((visibility("default"), noinline))
#define DATA extern "C" __attribute__((visibility("default")))
#endif

struct Entity { void *table; int index; Entity *next; float speed; };
typedef int (*Get)(int);
typedef unsigned (*GetUnsigned)(int);
typedef Entity *(*Find)(int);
DATA Get give = 0;
DATA GetUnsigned give_unsigned = 0;
DATA Find find = 0;

// 0 and a member; 0 and a call.
EXPORT int index_of(Entity *one) {
    int index;
    if (one == 0) index = 0; else index = one->index;
    give(index);
    return index + 1;
}
EXPORT Entity *next_of(Entity *one) {
    Entity *found;
    if (one == 0) found = 0; else found = one->next;
    give(3);
    return found;
}
EXPORT float speed_of(Entity *one) {
    float speed;
    if (one) speed = one->speed; else speed = 1.5f;
    give(3);
    return speed * 2.0f;
}
// One arm is negative or not, the other never is, and the result is wider.
EXPORT long long wider(int which, int with) {
    long long result;
    if (which > 3) result = give(with); else result = give_unsigned(with);
    give(7);
    return result;
}
// Two values for one test: one choice of a pair.
EXPORT int pair(Entity *one, int with) {
    int a, b;
    if (one) { a = one->index; give(with); b = 5; } else { a = 0; b = give(8); }
    return a * 7 + b;
}
// The variable of a loop's test, and one only its body has.
EXPORT int sum(Entity *one, int count) {
    int total = 0;
    for (int i = 0; i < count; i++) {
        Entity *found = find(i);
        int more;
        if (found == 0) more = 1; else more = found->index;
        give(more);
        total += more * 3;
    }
    return total;
}
