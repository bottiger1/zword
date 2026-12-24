// Each function ends in a call through a pointer that takes no parameter:
// from its code alone, what that call was given is open.
#include "lib.h"
#define API extern "C" __declspec(dllexport)
API void (*volatile hook)() = nullptr;
API volatile long long kept = 0;
extern "C" int _fltused = 0;

void Pool::add(Item *item) { item->next = first; first = item; hook(); }
int Pool::count() const { kept = size; hook(); return size; }
void Pool::trim(int most) { kept = most + 3; hook(); }
Large Pool::sizes(int from) { hook(); return {from, size, 0}; }
Joined::Joined(int own) : own(own) { hook(); }
void one(int a) { kept = a; hook(); }
int link(Item *a, Item *b, const char *name, Item *last) {
    a->next = b; b->next = last; kept = name[0]; hook(); return (int)b->id;
}
void scale(float by, int times) { kept = (long long)(by * times); hook(); }
void mode(Mode m, void (*done)(int)) { kept = m; done(3); hook(); }
void logged(const char *format, ...) { kept = format[0]; hook(); }
Small small(int a) { hook(); return {a, 1}; }
Large large(int a) { hook(); return {a, 1, 2}; }
void whole(Small s) { kept = s.a + 4; hook(); }
void copy(char *__restrict to, int size) { to[size] = 0; hook(); }
void through(int (Pool::*member)() const) { kept = member != nullptr; hook(); }
void __vectorcall fast(int a) { kept = a + 1; hook(); }
void same_a(int a) { kept = a + 2; hook(); }
void same_b(int a, int b) { kept = a + 2; hook(); }
