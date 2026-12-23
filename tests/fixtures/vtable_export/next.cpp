// Built twice: PART 1 with type information, PART 2 without. The linker puts
// the tables one after the other.
#if PART == 1

struct Typed {
    virtual int here();
    virtual int there();
    int number;
};
int Typed::here() { return number; }
int Typed::there() { return number + 1; }
extern "C" __declspec(dllexport) Typed *make_typed() { return new Typed; }

#else

#ifdef MADE

// Code stores the table in a new object.
struct Next {
    virtual int only(int) const;
    int number;
};
int Next::only(int by) const { return by ^ number; }
extern "C" __declspec(dllexport) Next *next() { return new Next; }

#else

// Only data holds the table's address.
struct Next {
    constexpr Next(int number) : number(number) {}
    virtual int one(int) const;
    virtual int two(int) const;
    int number;
};
int Next::one(int by) const { return by ^ number; }
int Next::two(int by) const { return by | number; }
Next object(6);
extern "C" __declspec(dllexport) const Next *next() { return &object; }

#endif
#endif
