// Functions that look like no other one of their release, and like another
// one of the next (-DNEXT): what moved a number moved the instructions too, or
// a function is gone and a new one has its code.
#include <vector>
#ifdef _MSC_VER
#define KEEP extern "C" __declspec(noinline) __declspec(dllexport)
#define HELD extern "C" __declspec(dllexport)
#else
#define KEEP extern "C" __attribute__((noinline, noclone, visibility("hidden")))
#define HELD extern "C" __attribute__((visibility("default")))
#endif

int total;

// A common base grows, so that each record is as large as the next one was:
// a shift divides by 8, a multiplication by 12.
struct item {
    int id;
#ifdef NEXT
    int flags;
#endif
};
struct coin : item { int worth; };
struct note : item { int worth, year; };
#define ROOM(type)                                                             \
    KEEP unsigned room_##type(unsigned bytes, unsigned used) {                 \
        if (used > bytes) return 0;                                            \
        return (bytes - used) / (unsigned)sizeof(type) + 1;                    \
    }
ROOM(coin) ROOM(note)
HELD unsigned rooms(unsigned a, unsigned b) { return room_coin(a, b) * 3 ^ room_note(b, a); }

#define LEFT(type)                                                             \
    KEEP long long left_##type(const std::vector<type> *all, long long used) { \
        return (long long)all->size() - used;                                  \
    }
LEFT(coin) LEFT(note)
HELD long long lefts(std::vector<coin> *a, std::vector<note> *b, long long used) {
    return left_coin(a, used) * 3 ^ left_note(b, used);
}

// The place in a ring whose size grows, by a mask or a multiplication.
#ifdef NEXT
enum { SMALL = 12, LARGE = 32 };
#else
enum { SMALL = 8, LARGE = 12 };
#endif
#define RING(name, size)                                                       \
    KEEP unsigned ring_##name(unsigned *head, unsigned by) {                   \
        unsigned next = *head + by;                                            \
        *head = next % size;                                                   \
        return next / size;                                                    \
    }
RING(small, SMALL) RING(large, LARGE)
HELD unsigned rings(unsigned *head, unsigned by) { return ring_small(head, by) * 5 + ring_large(head, by); }

// Members that records of numbers describe.
struct belt {
#ifdef NEXT
    int hook;
#endif
    int purse, knife, flask;
};
struct field { int offset, size, type, limit; };
KEEP int fetch(const belt *from, const field *what, int by) {
    int sum = 0;
    for (int i = 0; i < what->size; i++) sum = sum * 31 + ((const char *)from)[what->offset + i];
    while (sum > what->limit && sum) { sum /= by; total++; }
    return sum;
}
#define READ(member)                                                           \
    static const field field_##member = {(int)__builtin_offsetof(belt, member), 4, 3, 100}; \
    KEEP int read_##member(const belt *from, int by) {                         \
        if (by < 1) return -1;                                                 \
        return fetch(from, &field_##member, by) + 1;                           \
    }
#ifdef NEXT
READ(hook)
#endif
READ(purse) READ(knife) READ(flask)
HELD int reads(const belt *from, int by) {
    int sum = read_purse(from, by) * 3 + read_knife(from, by);
#ifdef NEXT
    sum ^= read_hook(from, by);
#endif
    return sum * 5 + read_flask(from, by);
}

// A function that is gone with the two it called, and three new ones with
// their code, which another function calls.
#define THREE(one, two, whole)                                                 \
    KEEP int one(int sum, int by) {                                            \
        while (by > 7) { sum ^= by / (sum | 1); by -= total++; }               \
        return sum * by;                                                       \
    }                                                                          \
    KEEP int two(int sum, int by) { if (by < 0) return sum; return sum * by + total; } \
    KEEP int whole(const char *text) {                                         \
        int sum = 5381;                                                        \
        while (*text) {                                                        \
            sum = one(sum, *text) % 1009;                                      \
            text++;                                                            \
            sum ^= two(sum, *text);                                            \
        }                                                                      \
        return sum;                                                            \
    }
#ifdef NEXT
THREE(blend_step, blend_mix, blend_all)
HELD int find(const char *text) { return *text; }
HELD int paint(const char *text) { return blend_all(text) | 0x7f000000; }
#else
THREE(crumb_step, crumb_mix, crumb_all)
HELD int find(const char *text) { return crumb_all(text) & 255; }
#endif

// A base class gains the virtual function its derived class loses.
struct lamp {
    int age, watts;
    virtual int glows(int by) { return age * by / (watts | 3); }
#ifdef NEXT
    virtual bool may_blink() { return false; }
#endif
};
struct torch : lamp {
#ifndef NEXT
    virtual bool may_drop() { return false; }
#endif
    virtual int burns(int by) { while (by > watts) by ^= age % (by | 1); return by; }
};
HELD lamp *lights(int which) {
    static lamp one;
    static torch other;
    return which ? &one : &other;
}

// Numbers that no size, place or value of an enumeration gives tell these,
// whatever moves.
KEEP unsigned greet(unsigned by) { return (by ^ by >> 15) * 0x9e3779b1u; }
KEEP unsigned leave(unsigned by) { return (by ^ by >> 15) * 0xc2b2ae35u; }
HELD unsigned meet(unsigned by) { return (greet(by) + leave(by)) * 0x85ebca77u; }
