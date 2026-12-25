// Functions that a number alone tells apart, at two releases (-DNEXT is the
// second): what is inserted before the numbers makes the code of each
// function that of the one before it.
#ifdef _MSC_VER
#define KEEP extern "C" __declspec(noinline) __declspec(dllexport)
#define SHOWN __declspec(dllexport)
#define HELD extern "C" __declspec(dllexport)
#else
#define KEEP extern "C" __attribute__((noipa, visibility("hidden")))
#define SHOWN __attribute__((visibility("hidden")))
#define HELD extern "C" __attribute__((visibility("default")))
#endif

struct tray {
#ifdef NEXT
    int spoons;
#endif
    int plates, cups, forks, bowls;
};

// More than a few instructions.
#define TRIM(member)                                                           \
    KEEP int trim_##member(tray *t, int low, int high) {                       \
        int value = t->member * 3 + 7;                                         \
        if (value < low) value = low;                                          \
        if (value > high) value = high;                                        \
        t->member = value;                                                     \
        return value ^ (value >> 3);                                           \
    }
#ifdef NEXT
TRIM(spoons)
#endif
TRIM(plates) TRIM(cups) TRIM(forks) TRIM(bowls)

// Without a caller: a table alone names them.
#define MIX(member)                                                            \
    KEEP unsigned mix_##member(tray *t, unsigned seed) {                       \
        unsigned hash = 77777;                                                 \
        for (int i = 0; i < 32; i += 8)                                        \
            hash = (hash ^ ((unsigned)t->member >> i & 255)) * 40503u;         \
        return hash + seed;                                                    \
    }
#ifdef NEXT
MIX(spoons)
#endif
MIX(plates) MIX(cups) MIX(forks) MIX(bowls)
typedef unsigned (*mixer)(tray *, unsigned);
extern const mixer mixers[];
const mixer mixers[] = {
#ifdef NEXT
    mix_spoons,
#endif
    mix_plates, mix_cups, mix_forks, mix_bowls};

// The values of an enumeration; zero is written by another instruction.
enum order {
#ifdef NEXT
    ORDER_GREET,
#endif
    ORDER_SEAT, ORDER_SERVE, ORDER_CLEAR
};
KEEP int deliver(int who, int what, const char *text, int length) {
    return (who * what + *text) ^ length;
}
#define CALL_OUT(name, value)                                                  \
    KEEP int call_##name(int who, const char *text, int length) {              \
        if (!text || length <= 0) return -1;                                   \
        int out = deliver(who, value, text, length);                           \
        return out < 0 ? -2 : out + 1;                                         \
    }
#ifdef NEXT
CALL_OUT(greet, ORDER_GREET)
#endif
CALL_OUT(seat, ORDER_SEAT) CALL_OUT(serve, ORDER_SERVE) CALL_OUT(clear, ORDER_CLEAR)

// Of a few instructions, all of which call one function.
struct label { const char *text; int length; };
struct menu {
#ifdef NEXT
    label note;
#endif
    label title, dish, drink;
};
KEEP int measure(label *l, int seed) {
    int out = seed;
    for (int i = 0; i < l->length; i++) out = out * 31 + l->text[i];
    return out;
}
#define SUM(member)                                                            \
    KEEP int sum_##member(menu *m) { return measure(&m->member, 7) + 1; }
#ifdef NEXT
SUM(note)
#endif
SUM(title) SUM(dish) SUM(drink)

// Two structures that grow: the smaller one is now as large as the larger
// one was, and is copied by the same instructions.
struct spot {
    double time;
#ifdef NEXT
    int mode;
#endif
    int at[2];
};
struct turn {
    double time;
#ifdef NEXT
    int mode;
#endif
    int at[4];
};
#define SHIFT(type)                                                            \
    KEEP int shift_##type(type *first, int count, const type *held) {          \
        int at = count;                                                        \
        while (at > 0 && held->time < first[at - 1].time) {                    \
            first[at] = first[at - 1];                                         \
            at--;                                                              \
        }                                                                      \
        first[at] = *held;                                                     \
        return at;                                                             \
    }
SHIFT(spot) SHIFT(turn)

// Virtual functions with one code, of which one is gone and one is new: the
// table is as long as it was.
struct SHOWN guest {
    int age, seat;
    guest(int years) : age(years), seat(1) {}
    virtual int pays(int by) { return age * by / (seat | 1); }
#ifdef NEXT
    virtual bool may_sing() { return false; }
#endif
    virtual bool may_sit() { return false; }
    virtual bool may_eat() { return false; }
    virtual bool may_leave() { return false; }
#ifndef NEXT
    virtual bool may_smoke() { return false; }
#endif
    virtual int waits(int by) { while (by > seat) by ^= age * by; return by * 0x9e3779b1u; }
    // Between two with a number that no size or place gives.
    virtual bool may_ask() { return true; }
    virtual int walks(int by) { return (by > age ? (seat ^ by) * age : by & seat) ^ 0xc2b2ae35u; }
};

// Told apart by what they refer to, whatever their numbers.
KEEP int note(const char *text, int count) {
    while (*text++ != 'x' && count > 0) count /= *text;
    return count;
}
#define NOTE(name, text)                                                       \
    KEEP int note_##name(int count) {                                          \
        if (count < 0) return 0;                                               \
        return note(text, count) + 1;                                          \
    }
NOTE(first, "the first of them") NOTE(second, "the second of them")
#ifdef NEXT
NOTE(third, "the third of them")
#endif

struct SHOWN regular : guest {
    regular(int years) : guest(years) {}
    int walks(int by) override { return (by | seat) * age * by; }
};
struct placed {};
inline void *operator new(decltype(sizeof(0)), void *at, placed) { return at; }
inline void operator delete(void *, void *, placed) {}
HELD guest *seat_guest(void *at, int age) {
    return age > 40 ? new (at, placed()) regular(age) : new (at, placed()) guest(age);
}
HELD unsigned entry(tray *t, menu *m, spot *s, turn *u, int a, int b) {
    unsigned out = mixers[a](t, b);
#ifdef NEXT
    out += trim_spoons(t, a, b) ^ call_greet(a, "a", b);
    out = out * 3 + sum_note(m) + note_third(b);
#endif
    out += trim_plates(t, a, b); out = out * 3 + trim_cups(t, a, b);
    out ^= trim_forks(t, a, b); out = out * 5 + trim_bowls(t, a, b);
    out += call_seat(a, "a", b); out ^= call_serve(a, "a", b); out += call_clear(a, "a", b);
    out ^= sum_title(m); out = out * 7 + sum_dish(m); out ^= sum_drink(m);
    out += shift_spot(s, a, s + b); out ^= shift_turn(u, b, u + a);
    out += note_first(a); out ^= note_second(b);
    return out;
}
