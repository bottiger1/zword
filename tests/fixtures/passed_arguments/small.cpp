// Calls of functions that take a `bool` and return an object of 1 to 8 bytes:
// in a register, or in memory whose address comes before the arguments.
// Build with ./build.sh msvc and ./build.sh gcc.
#ifdef __GNUC__
#define EXPORT extern "C" __attribute__((noinline))
#define NOINLINE __attribute__((noinline))
#else
#define EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
#define NOINLINE __declspec(noinline)
#endif

struct One { char a; };
struct Two { char a, b; };
struct Four { int a; };
struct Eight { int a, b; };
// Classes: Microsoft x64 returns those in memory, System V only `Copied`.
struct Made { int a; Made(int a) : a(a) {} };
struct Copied { int a, b; Copied(int a) : a(a), b(a + 1) {} Copied(const Copied &from) : a(from.a), b(from.b) {} };

union Word { long long all; bool on; };
struct Maker {
    int kind;
    NOINLINE Four four(bool on);
    NOINLINE Eight eight(bool on);
    NOINLINE Copied copied(bool on);
    static NOINLINE Eight eight_of(bool on);
    static NOINLINE Copied copied_of(bool on);
};
struct Holder { Word word; Maker *maker; int n; };

static volatile int kept;
NOINLINE One one(bool on) { kept = on; One r = {(char)(on ? 3 : 4)}; return r; }
NOINLINE Two two(bool on) { kept = on; Two r = {(char)on, 1}; return r; }
NOINLINE Four four(bool on) { kept = on; Four r = {on ? 7 : 9}; return r; }
NOINLINE Eight eight(bool on) { kept = on; Eight r = {on ? 7 : 9, kept}; return r; }
NOINLINE Eight eight_after(int n, bool on) { kept = on; Eight r = {on ? 7 : 9, n}; return r; }
NOINLINE Made made(bool on) { kept = on; return Made(on ? 4 : 5); }
NOINLINE Copied copied(bool on) { kept = on; return Copied(on ? 4 : 5); }
NOINLINE Copied copied_after(int n, bool on) { kept = on; return Copied(on ? 4 : n); }
Four Maker::four(bool on) { kept = on; Four r = {on ? kind : 1}; return r; }
Eight Maker::eight(bool on) { kept = on; Eight r = {on ? kind : 1, kind}; return r; }
Copied Maker::copied(bool on) { kept = on; return Copied(on ? kind : 1); }
Eight Maker::eight_of(bool on) { kept = on; Eight r = {on ? 1 : 3, 3}; return r; }
Copied Maker::copied_of(bool on) { kept = on; return Copied(on ? 1 : 3); }

// The low byte of a register that holds more.
#define LOW(name, call) EXPORT int name(Holder *h) { Word w = h->word; return w.all ? (int)(call).a + 1 : 0; }
LOW(low_one, one(w.on))
LOW(low_two, two(w.on))
LOW(low_four, four(w.on))
LOW(low_eight, eight(w.on))
LOW(low_after, eight_after(h->n, w.on))
LOW(low_made, made(w.on))
LOW(low_copied, copied(w.on))
LOW(low_copied_after, copied_after(h->n, w.on))
LOW(low_member_four, h->maker->four(w.on))
LOW(low_member_eight, h->maker->eight(w.on))
LOW(low_member_copied, h->maker->copied(w.on))
LOW(low_static_eight, Maker::eight_of(w.on))
LOW(low_static_copied, Maker::copied_of(w.on))
// A comparison set in the low byte of the register that held the pointer.
#define SET(name, call) EXPORT int name(Holder *h) { int n = h->n; return (call).a + 1; }
SET(set_one, one(n != 0))
SET(set_four, four(n != 0))
SET(set_eight, eight(n != 0))
SET(set_made, made(n != 0))
SET(set_copied, copied(n != 0))
SET(set_static_eight, Maker::eight_of(n != 0))
// The call is the last thing the function does.
EXPORT Eight tail_eight(Holder *h) { Word w = h->word; if (w.all) return eight(w.on); Eight r = {0, 0}; return r; }
EXPORT Four tail_four(Holder *h) { Word w = h->word; if (w.all) return four(w.on); Four r = {0}; return r; }
EXPORT Made tail_made(Holder *h) { Word w = h->word; if (w.all) return made(w.on); return Made(0); }
EXPORT Copied tail_copied(Holder *h) { Word w = h->word; if (w.all) return copied(w.on); return Copied(0); }
EXPORT Four hand_four(long long all) { return four((bool &)all); }
