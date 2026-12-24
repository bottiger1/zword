// Built as two parts that the linker puts one after the other: a class, and
// an array that code indexes from FIRST.
#define API extern "C" __attribute__((visibility("default")))
#if PART == 1

struct Typed {
    virtual int here(int);
    virtual int there(int);
    virtual int more(int);
    virtual int last(int);
    int number;
};
int Typed::here(int by) { return number + by; }
int Typed::there(int by) { return number - by; }
int Typed::more(int by) { return number * by; }
int Typed::last(int by) { return number ^ by; }
API Typed *make_typed() { return new Typed; }

#else

int one = 1, two = 2;
extern int *const numbers[2];
int *const numbers[2] = {&one, &two};
// For FIRST 1 the compiler takes the address numbers - 8.
API int sum(long count) {
    int all = 0;
    for (long at = count; at > 0; at--)
        all += *numbers[at - FIRST] * at;
    return all;
}
API int pick(long at) { return *numbers[at]; }

#endif
