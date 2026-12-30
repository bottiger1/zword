// Calls of functions that take a floating-point parameter before an integer
// one. System V passes each kind in registers of its own; the callee's C++
// symbol says in which order the source has them.
#define NI __attribute__((noipa, visibility("default")))
#define EX extern "C" NI

int state[16];

NI int blend(int *to, int step, float weight, short bias, int low, int high) {
    *to = step + bias * low - high + (int)(weight * 3.0f);
    return low;
}
EX int calls_blend(int *to, int a) { return blend(to, a, 2.5f, 7, a + 1, 9) + 1; }

struct Dial {
    int at;
    NI int turn(float by, int limit);
    NI int lazy(float by, int limit, int);
    NI static int fixed(float by, int limit, int more);
};
int Dial::turn(float by, int limit) { return at = (int)(by * 2.0f) + limit; }
int Dial::lazy(float by, int limit, int) { return at = (int)(by * 4.0f) + limit; }
int Dial::fixed(float by, int limit, int more) { return state[1] = (int)by + limit * more; }
EX int calls_turn(Dial *dial, int a) { return dial->turn(1.5f, a + 3) + 1; }
EX int calls_lazy(Dial *dial, int a) { return dial->lazy(11.5f, a + 12, 8) + 1; }
EX int calls_fixed(int a) { return Dial::fixed(0.5f, a + 4, 6) + 1; }

struct Big { long word[4]; };
NI Big large(double by, int limit) { return {{(long)by, limit * 2, 3, 4}}; }
EX long calls_large(int a) { return large(4.5, a + 5).word[1] + 1; }

// Eight integers: the last two are on the stack.
NI int eight(double by, int a, int b, int c, int d, int e, int f, int g, int h) {
    state[2] = a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7 + h * 8 + (int)by;
    return h;
}
EX int calls_eight(int a) { return eight(6.5, a, 12, 13, 14, 15, 16, 17, 18) + 1; }

// The compiler gives the callee's first register away unread: its symbol
// still has the parameter.
NI int unread(int, float by, int limit) { return state[3] = (int)by + limit; }
EX int calls_unread(int a) { return unread(21, 7.5f, a + 6) + 1; }

NI int many(float by, const char *text, ...) {
    __builtin_va_list list;
    __builtin_va_start(list, text);
    int sum = (int)by + __builtin_va_arg(list, int);
    __builtin_va_end(list);
    return state[4] = sum;
}
EX int calls_many(int a) { return many(8.5f, "%", a + 7) + 1; }

struct Pair { long a, b; };
NI int held(Pair pair, float by, int limit) { return state[5] = (int)(pair.a + pair.b * 2 + by) + limit; }
EX int calls_held(int a) { return held({a, 31}, 9.5f, 32) + 1; }

// Nine floating-point parameters: the last is on the stack.
NI int nine(float a, float b, float c, float d, float e, float f, float g, float h, float i, int limit) {
    return state[6] = (int)(a + b * c + d * e + f * g + h * i) + limit;
}
EX int calls_nine(int a) { return nine(1, 2, 3, 4, 5, 6, 7, 8, 9, a + 8) + 1; }

// Another library's: only the symbol of the import says it. A constructor
// takes `this` and gives nothing back; a function may return an object, whose
// address would be one argument more.
struct Far {
    long at;
    Far(int level, float by, const char *text);
};
EX long calls_built(int a) {
    Far far(a + 9, 3.5f, "far");
    return far.at + 1;
}
int distant(int level, float by, const char *text);
EX int calls_distant(int a) { return distant(a + 11, 10.5f, "off") + 1; }

// Optimised for size: `push rdx` only makes room on the stack, and `pop rax`
// takes it back. The caller's own third parameter is still in RDX.
extern "C" int note(int);
NI __attribute__((cold)) void fill(float scale, int low, int high) {
    state[low / 4] = high + (int)scale;
    for (int i = low; i < high; i++) note(i);
}
EX int calls_fill(int a, int b, int c) {
    state[a] = c;
    fill(3.5f, 5, 9);
    return b;
}

// Integer parameters first: nothing to say.
NI int after(int a, float by) { return state[7] = a + (int)by; }
EX int calls_after(int a) { return after(a + 10, 5.5f) + 1; }
