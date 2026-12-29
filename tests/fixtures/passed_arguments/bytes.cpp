// Calls that pass one byte of a register that holds more.
// Build with ./build.sh msvc.
#define EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
#define NOINLINE __declspec(noinline)

struct Item { int kind; Item *next; };
struct Big { long long a, b, c; };
struct Option { bool on; bool other; short few; int many; };
union Word { long long all; Option option; bool on; };
union Half { unsigned all; bool on; char few; };
enum class Switch : bool { Off, On };
struct Sink {
    virtual int none() = 0;
    virtual int flag(bool on) = 0;
    virtual int two(Item *item, bool on) = 0;
    virtual int mix(bool on, Item *item) = 0;
    virtual void act(bool on) = 0;
    virtual int turn(Switch to) = 0;
    virtual int few(char few) = 0;
    virtual int many(int many) = 0;
    virtual Big made(bool on) = 0;
};
struct Holder { Option option; Sink *sink; Item *item; Word word; Half half; int n; bool one; };

extern "C" __declspec(dllexport) int kept = 0;
NOINLINE int direct(bool on) { kept = on; return on ? 7 : 9; }
NOINLINE int direct_turn(Switch to) { kept = (int)to; return kept + 7; }
NOINLINE Big direct_made(bool on) { Big b = {on, kept, 3}; kept += on; return b; }

// The register is wanted for something else before the call: a note names it.
EXPORT int option_flag(Holder *h) { Option o = h->option; return o.many > 3 ? h->sink->flag(o.on) + 1 : 0; }
EXPORT int word_flag(Holder *h) { Word w = h->word; return w.all ? h->sink->flag(w.on) + 1 : 0; }
EXPORT int word_two(Holder *h) { Word w = h->word; Item *i = h->item; return w.all && i ? h->sink->two(i, w.on) + 1 : 0; }
EXPORT int word_mix(Holder *h) { Word w = h->word; Item *i = h->item; return w.all && i ? h->sink->mix(w.on, i) + 1 : 0; }
EXPORT void word_act(Holder *h) { Word w = h->word; if (w.all) h->sink->act(w.on); }
EXPORT int word_turn(Holder *h) { Word w = h->word; return w.all ? h->sink->turn((Switch &)w.on) + 1 : 0; }
EXPORT int half_flag(Holder *h) { Half u; u.all = h->half.all; return u.all > 3 ? h->sink->flag(u.on) + 1 : 0; }
EXPORT int int_flag(Holder *h) { int n = h->n; return n > 3 ? h->sink->flag((bool &)n) + 1 : 0; }
EXPORT int int_two(Holder *h) { Item *i = h->item; int n = h->n; return i && n > 3 ? h->sink->two(i, (bool &)n) + 1 : 0; }
EXPORT int received_flag(Holder *h, int n) { return n > 3 ? h->sink->flag((bool &)n) + 1 : 0; }
EXPORT int received_two(Holder *h, Item *i, long long n) { return n > 3 ? h->sink->two(i, (bool &)n) + 1 : 0; }
EXPORT int word_direct(Holder *h) { Word w = h->word; return w.all ? direct(w.on) + 1 : 0; }
EXPORT int word_direct_turn(Holder *h) { Word w = h->word; return w.all ? direct_turn((Switch &)w.on) + 1 : 0; }
// A result in memory takes the place before.
EXPORT int word_made(Holder *h) { Word w = h->word; return w.all ? (int)h->sink->made(w.on).b : 0; }
EXPORT int word_direct_made(Holder *h) { Word w = h->word; return w.all ? (int)direct_made(w.on).b : 0; }
// These are the byte, or C takes it itself.
EXPORT int one_flag(Holder *h) { bool b = h->one; return b ? h->sink->flag(b) + 1 : 0; }
EXPORT int tested_flag(Holder *h) { int n = h->n; return h->sink->flag(n > 3) + 1; }
EXPORT int always_flag(Holder *h) { return h->sink->flag(true) + h->n; }
EXPORT int word_few(Holder *h) { Half u; u.all = h->half.all; return u.all > 3 ? h->sink->few(u.few) + 1 : 0; }
EXPORT int word_many(Holder *h) { Word w = h->word; return w.all ? h->sink->many((int)w.all) + 1 : 0; }
