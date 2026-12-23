// Built twice: PART 1 without type information, PART 2 with it.
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#define EXPORTED extern "C" __declspec(dllexport)
#else
#define NOINLINE __attribute__((noinline))
#define EXPORTED extern "C" __attribute__((visibility("default")))
#endif

#if PART == 1

// Its only object is on the stack.
struct Local {
    virtual int only(int);
    int number;
};
NOINLINE int Local::only(int by) { return by + number; }
NOINLINE int ask(Local *local, int by) { return local->only(by); }

// Its only object is in data from the start: no code stores its table.
struct Fixed {
    constexpr Fixed(int number) : number(number) {}
    virtual int one(int) const;
    virtual int two(int) const;
    int number;
};
NOINLINE int Fixed::one(int by) const { return by ^ number; }
NOINLINE int Fixed::two(int by) const { return by | number; }
Fixed fixed(5);
NOINLINE int ask(Fixed *fixed, int by) { return fixed->one(by) + fixed->two(by); }

EXPORTED int asked(int by) {
    Local local;
    local.number = by;
    return ask(&local, by) + ask(&fixed, by);
}

#else

struct Typed {
    virtual int here();
    virtual int there();
    int number;
};
int Typed::here() { return number; }
int Typed::there() { return number + 1; }
EXPORTED Typed *make_typed() { return new Typed; }

#endif
