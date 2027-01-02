// Functions that hand argument registers on to code not known, and callers
// that leave those registers unset. See README.md. Never run.
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
typedef unsigned long long u64;

struct Pool {
    virtual void *take(u64 size);
    virtual void *take_as(u64 size, u64 kind);
    virtual int busy();
};
extern "C" {
__declspec(dllexport) Pool *pool;
__declspec(dllexport) void (*hook)();
__declspec(dllexport) void (*float_hook)(float);
__declspec(dllexport) float level;
__declspec(dllexport) u64 kept[8];
}

// One parameter. R8 and R9 reach the jump as they came.
EX void *grab(u64 size) { return pool->take(size); }
// Two parameters. R9 reaches the jump.
EX void *grab_as(u64 size, u64 kind) { return pool->take_as(size, kind); }
// No parameter: everything reaches the jump.
EX void poke() { hook(); }
// A number in XMM0, which reaches the jump with everything else.
EX void emit(float value) { float_hook(value); }
EX float measure(u64 at) { return pool->busy() ? level : (float)at; }

// `grab` destroys RDX, R8 and R9 for the second call.
EX void twice(u64 size) {
    kept[0] = (u64)grab(size);
    kept[1] = (u64)grab(size + 8);
}
EX void *pass_one(u64 size) { return grab(size * 2); }
// As `grab`. RDX holds what is left of `at` when `pass_left` calls it.
EX void *seize(u64 size) { return pool->take(size); }
EX void seize_twice(u64 size) {
    kept[0] = (u64)seize(size);
    kept[1] = (u64)seize(size + 8);
}
EX void *pass_left(u64 size, u64 at) {
    kept[at & 7] = size;
    kept[at + 1 & 7] = at;
    return seize(size * 2);
}

EX void twice_as(u64 size) {
    kept[0] = (u64)grab_as(size, 1);
    kept[1] = (u64)grab_as(size, 2);
}
EX void *pass_two(u64 size, u64 kind) { return grab_as(size * 2, kind); }

// The call before returns an integer, which is read: XMM0 holds no result.
EX void poke_twice(u64 size) {
    if (pool->busy()) poke();
    kept[2] = size;
}
EX void pass_none() {
    kept[3] = 1;
    poke();
}

// `emit` takes what `measure` left in XMM0: RCX alone is unset.
EX void emit_measured(u64 at) {
    emit(measure(at));
    kept[4] = at;
}
EX void pass_number(float value) {
    kept[5] = 1;
    emit(value);
}

// Numbers in XMM0 and XMM1. `tell_twice` leaves every integer register unset:
// the call before returns an integer, which is read.
EX void tell(float value) { float_hook(value); }
EX void tell_twice(u64 size) {
    if (pool->busy()) tell(level);
    kept[2] = size;
}
EX void pass_tell(float value) {
    kept[3] = 1;
    tell(value);
}
// The number is what the call before returned.
EX void tell_measured(u64 at) {
    tell(measure(at));
    kept[4] = at;
}
EX void tell_at(u64 at, float) { ((void (*)(u64))hook)(at); }
EX void tell_at_twice(u64 at) {
    if (pool->busy()) tell_at(at, level);
    kept[2] = at;
}
EX void pass_tell_at(u64 at, float value) {
    kept[3] = 1;
    tell_at(at, value);
}

// No call says anything of `lone`'s registers: each caller only hands on.
EX void *lone(u64 size) { return pool->take(size); }
EX void *pass_lone(u64 size) { return lone(size + 1); }

// A class without members takes RDX and leaves it unset; `kind` is in R8.
struct Tag {};
EX void *tagged(u64 size, Tag, u64 kind) { return pool->take_as(size, kind); }
// Hands R8 on.
struct Third { virtual void *take(u64 size, u64 kind); };
extern "C" {
__declspec(dllexport) Third *third;
int _fltused = 0;
}

EX void *tag_on(u64 size, Tag, u64) { return ((void *(*)(Third *, u64))(*(void ***)third)[0])(third, size); }
EX void tag_twice(u64 size) {
    kept[6] = (u64)tag_on(size, Tag(), 1);
    kept[7] = (u64)tag_on(size, Tag(), 2);
}
EX void *pass_tag(u64 size, u64, u64 kind) { return tag_on(size * 2, Tag(), kind); }

// Ends the program: the code behind a call of it is reached past it only.
EX __declspec(noreturn) void stop() { for (;;) kept[0]++; }
// Takes RCX, and hands it on with the rest.
EX void leave(u64) { hook(); }
EX void stop_or_leave(u64 at) {
    if (!kept[1]) stop();
    leave(at);
}
EX void pass_leave(u64 at) {
    kept[2] = 1;
    leave(at);
}

// Two functions of the same code, which a linker may merge: one takes a number
// beside the object.
struct Part { virtual void stop(); };
struct Bag { virtual void drop(u64 number); };
EX void halt(Part *part) { part->stop(); }
EX void drop(Bag *bag, u64 number) { bag->drop(number); }
EX void halt_twice(Part *part) {
    halt(part);
    halt(part + 1);
    kept[0] = 1;
}
EX void drop_next(Bag *bag, u64 at) {
    drop(bag, kept[at & 7]);
    kept[3] = 1;
}
EX void pass_drop(Bag *bag, u64 number) {
    kept[6]--;
    drop(bag + 1, number);
}

// Classes that add nothing to destroy: the deleting destructors the compiler
// makes for the three of one base are equal.
void *operator new(decltype(sizeof 0), void *at) { return at; }
void operator delete(void *, void *) {}
__declspec(noinline) void operator delete(void *, decltype(sizeof 0)) { kept[7]++; }
template <int N> struct Base {
    virtual ~Base() { kept[N & 7] = number; }
    u64 number;
};
template <int N, int K> struct Derived : Base<N> {
    virtual u64 id() { return N * 8 + K; }
};
template <int N> void make(u64 *at) {
    new (at) Derived<N, 0>;
    new (at + 2) Derived<N, 1>;
    new (at + 4) Derived<N, 2>;
}
EX void make_all(u64 *at) {
    make<1>(at);
    make<2>(at + 6);
    make<3>(at + 12);
    make<4>(at + 18);
    make<5>(at + 24);
    make<6>(at + 30);
    make<7>(at + 36);
    make<8>(at + 42);
    make<9>(at + 48);
}
