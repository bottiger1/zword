// Built as three parts that the linker puts one after the other: a class,
// constant data that begins with a function, and the code that uses it.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#else
#define API extern "C" __attribute__((visibility("default")))
#endif
typedef int (*Function)(int);
struct Pair {
    Function function;
    long long number;
};
extern const Function hook;
extern const Pair pairs[2];

#if PART == 1

struct Typed {
    virtual int here(int);
    virtual int there(int);
    int number;
};
int Typed::here(int by) { return number + by; }
int Typed::there(int by) { return number * by; }
API Typed *make_typed() { return new Typed; }

#elif PART == 2

int one(int by) { return by * 3 + 7; }
int two(int by) { return by * 5 - 9; }
#ifdef PAIRS
const Pair pairs[2] = {{one, 3}, {two, 4}};
#else
const Function hook = one;
#endif

#else

#ifdef PAIRS
// Only the second pair.
API int use(int by) { return pairs[1].function(by); }
#else
// The pointer is read where it stands: its address is in no register.
API int use(int by) { return hook(by) + 1; }
#endif

#endif
