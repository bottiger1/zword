#include "lib.h"
#define NOINLINE __declspec(noinline)
#define API extern "C" __declspec(dllexport)
extern "C" int _fltused = 0;
API void *(*volatile source)(long long) = nullptr;
API int (*volatile counter)(int) = nullptr;
API float (*volatile scale)(int) = nullptr;
API volatile int seen = 0;

NOINLINE bool is_seen(int n) { return counter(n) == seen; }
Node *fresh(int n) { seen = n; return (Node *)source(n * 16LL); }
const char *label(int n) {
    if (n == 0) return nullptr;
    seen = n + 1;
    return (const char *)source(n);
}
int number(int n) {
    if (n == 0) return -1;
    seen = n + 2;
    return counter(n);
}
unsigned char letter(int n) {
    if (n == 0) return 'z';
    seen = n + 3;
    return (unsigned char)counter(n);
}
bool ready(int n) {
    if (n == 0) return true;
    seen = n + 4;
    return ((bool (*)(int))counter)(n);
}
bool passed(int n) {
    if (n == 0) return false;
    seen = n + 13;
    return is_seen(n);
}
bool above(int n) {
    if (n == 0) return false;
    seen = n + 14;
    bool most = counter(n) > n;
    seen = n;
    return most;
}
Mode mode(int n) {
    if (n == 0) return Fast;
    seen = n + 5;
    return (Mode)counter(n);
}
Node &nearest(int n) {
    if (n == 0) return *(Node *)nullptr;
    seen = n + 6;
    return *(Node *)source(n);
}
long long both(int n) { seen = n + 7; return (long long)source(n); }
float weight(int n) {
    if (n == 0) return 0;
    seen = n + 8;
    return scale(n);
}
void drop(int n) {
    if (n == 0) return;
    seen = n + 9;
    source(n);
}
Large large(int n) { seen = n + 10; source(n); return {n, seen, 2}; }
Node *merged_a(int n) { if (n == 0) return nullptr; seen = n + 11; return (Node *)source(n); }
Large *merged_b(int n) { if (n == 0) return nullptr; seen = n + 11; return (Large *)source(n); }

NOINLINE void note(int n) { seen = n; }
int kept(Node *node) { int id = (int)node->id; note(3); return id; }

template <class T> T *Arena<T>::take(long long n) {
    if (n == 0) return nullptr;
    seen = 12;
    return (T *)source(n * sizeof(T));
}
template struct Arena<char>;
template struct Arena<Node>;
