// Calls whose argument counts the C++ symbols of caller and callee give:
// a variadic callee handed a register its caller never wrote, and a stack
// argument whose slot a later `pop` loads.
#ifdef _MSC_VER
#include <stdarg.h>
#define NI __declspec(noinline, dllexport)
#define EX extern "C" NI
#define IM extern "C" __declspec(dllimport)
#else
typedef __builtin_va_list va_list;
#define va_start __builtin_va_start
#define va_arg __builtin_va_arg
#define va_end __builtin_va_end
#define NI __attribute__((noipa, visibility("default")))
#define EX extern "C" NI
#define IM extern "C"
#endif

int state[16];

// Variadic: its prologue saves every argument register after `text`.
template <int N>
NI int record(int (&to)[N], const char *text, ...) {
    va_list list;
    va_start(list, text);
    int sum = N;
    for (; *text; ++text)
        if (*text == '%') sum += va_arg(list, int);
    va_end(list);
    to[0] = sum;
    return sum;
}

// The same without a C++ symbol.
EX int tally(int *to, const char *text, ...) {
    va_list list;
    va_start(list, text);
    int sum = 0;
    for (; *text; ++text)
        if (*text == '%') sum += va_arg(list, int);
    va_end(list);
    *to = sum;
    return sum;
}

struct Log {
    int lines[4];
    int count;
    NI int note(int level, int amount);
    NI int both(int level, int amount) const;
};

// `amount` stays in its register: nothing here writes or reads it.
int Log::note(int level, int amount) {
    count = level;
    record(lines, "line %", amount);
    state[1] = count;
    return 1;
}

int Log::both(int level, int amount) const {
    state[2] = level;
    record(state, "sum % %", level, amount);
    return 2;
}

EX int noted(int level, int amount) {
    state[3] = level;
    tally(state, "line %", amount);
    return 3;
}

// Takes a parameter it never uses: its symbol alone says so.
NI int spare(int a, int, const char *) { return a + 1; }

NI int asks_spare(int a, int b) { return spare(b, a, "x") + state[4]; }

// Seven integer arguments, the last on the stack.
NI int seven(int a, int b, int c, int d, int e, int f, int g) {
    state[5] = a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7;
    return g;
}

NI int two(int a, int b) { return state[a] - b; }

// The stack the seventh argument took is given back with `pop`, into the
// registers `two` could take arguments in.
NI int gives_back(int a, int b) {
    if (seven(a, b, 3, 4, 5, 6, 0) > a) state[6] = 1;
    return two(a, b) + 1;
}

typedef int (*Any)(int);
NI int gives_back_to_a_pointer(Any any, int a) {
    if (seven(a, 2, 3, 4, 5, 6, 9) > a) state[7] = 1;
    return any(a) + 1;
}

// Another library's variadic function: nothing of its code is known.
IM int another(int level, const char *text, ...);
EX int asks_another(const char *name) {
    another(state[8], "name %", name);
    return 4;
}

#ifndef _MSC_VER
// The same with a C++ symbol: `...` is part of its name.
int distant(int level, const char *text, ...);
EX int asks_distant(const char *name) {
    distant(state[9], "name %", name);
    return 5;
}
#endif

EX int uses(Log *log, int a, int b) {
    return log->note(a, b) + log->both(a, b) + asks_spare(a, b) + gives_back(a, b) +
           gives_back_to_a_pointer((Any)noted, a);
}
