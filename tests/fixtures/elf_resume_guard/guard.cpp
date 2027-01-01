// Functions with a stack canary and cleanups. The cold part of each ends in
// a call of __stack_chk_fail, and the cold part of the next one follows it:
// that of `single` keeps the exception object in the register in which the
// one of `inner` keeps the address of its object, the argument of `note`.
typedef unsigned long u64;
typedef unsigned u32;
extern "C" u64 may(u64 value);
extern "C" void touch(u64 *at);
extern "C" u64 total;
u64 total;

extern "C" __attribute__((noinline)) void note(const u64 *at) {
    total += at[0] * 31 + at[1];
}

struct Guard {
    u64 first;
    u32 second, third;
    explicit Guard(u64 value) : first(value), second((u32)value + 1), third(7) {
        note(&first);
    }
    ~Guard() { note(&first); }
};

#define PAIR(n)                                                                \
    extern "C" u64 single_##n(u64 value) {                                     \
        Guard guard(value);                                                    \
        u64 sum = may(value);                                                  \
        return sum + guard.second + n;                                         \
    }                                                                          \
    extern "C" u64 inner_##n(u64 value, u64 other) {                           \
        Guard guard(value);                                                    \
        {                                                                      \
            Guard inner(other);                                                \
            touch(&inner.first);                                               \
            guard.second += inner.third;                                       \
        }                                                                      \
        return may(guard.second) + guard.first + n;                            \
    }

PAIR(1)
PAIR(2)
PAIR(3)
PAIR(4)
PAIR(5)
PAIR(6)
PAIR(7)
PAIR(8)
PAIR(9)
