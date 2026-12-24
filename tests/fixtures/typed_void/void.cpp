// Functions declared `void`, whose code leaves something in RAX: the address
// of a global it stored last, or what the function it ends in returned.
#include <stdint.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define OWN extern "C" __declspec(noinline)
extern "C" int _fltused = 0;

struct Entry { const char *name; Entry *next; };
struct Sink { virtual int64_t put(Entry *e); virtual int64_t flush(int how); int64_t left; };

Entry first = { "first", 0 };
Entry *volatile head = 0;
Sink *sink = 0;
int64_t total = 0;

// The address stored is left in RAX.
API void enlist(void) {
    first.next = head;
    head = &first;
}

// Ends in a jump to what `flush` is for the object, in both arms.
API void drain(Entry *e) {
    if (e->next) sink->flush(2);
    else sink->put(e);
}

// Declared `void`, and called as what returns a value.
typedef Entry *(*Gives)(int64_t);
OWN void enter(int64_t by) {
    total += by;
    head = &first;
}
API int64_t entered(int64_t by) {
    Entry *got = ((Gives)enter)(by);
    return got->next ? total : by;
}

// Its result is one: no `void`.
API Entry *newest(int64_t by) {
    total -= by;
    head = &first;
    return &first;
}

int64_t Sink::put(Entry *e) { return left += e->next != 0; }
int64_t Sink::flush(int how) { return left -= how; }
Sink one;
API void open(void) { sink = &one; }
