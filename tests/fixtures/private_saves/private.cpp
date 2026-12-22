// Functions that save preserved registers beside a local object they access
// through a computed address. Built by build.sh with GCC and MSVC. Never
// run.
#ifdef _MSC_VER
#include <malloc.h>
#include <setjmp.h>
#include <stdarg.h>
#include <windows.h>
#define N extern "C" __declspec(dllexport) __declspec(noinline)
#define STACK(n) _alloca(n)
#define E extern "C" __declspec(dllimport)
#else
#include <stdarg.h>
#define N extern "C" __attribute__((noinline, visibility("default")))
#define STACK(n) __builtin_alloca(n)
#define E extern "C"
typedef long jmp_buf[32];
extern "C" int _setjmp(long *) __attribute__((returns_twice));
#endif
E void fill(void *p, int n);
E int probe(const void *p);
E int use(int c);

// A pointer stepped over a local array until a zero.
N int walk(const char *s, int n) {
    char text[64];
    fill(text, n);
    int sum = probe(s);
    for (const char *p = text; *p; p++) sum += use(*p) * n;
    return sum + probe(s);
}
// An index of unknown range, read and written.
N long long pick(const void *o, int i, int j) {
    long long table[8];
    fill(table, i);
    long long first = probe(o);
    table[j] = first;
    fill(table, j);
    return table[i] + first + probe(o);
}
// The bytes of a parameter, which Microsoft x64 keeps in its home slot,
// beside the ones registers are saved in.
N int bytes_of(long long value, int n) {
    fill(&value, n);
    int sum = 0;
    for (int i = 0; i < n; i++) sum += use(reinterpret_cast<char *>(&value)[i]) * n;
    return sum;
}
// An alloca and a local array.
N int stack_room(const void *o, int n, int i) {
    char fixed[32];
    char *room = static_cast<char *>(STACK(n));
    fill(fixed, i);
    fill(room, n);
    return probe(o) + room[i] + fixed[n];
}
// `setjmp` returning twice.
N int twice(const void *o, int n) {
    jmp_buf state;
    int table[16];
    fill(table, n);
#ifdef _MSC_VER
    if (setjmp(state)) return table[n] + probe(o);
#else
    if (_setjmp(state)) return table[n] + probe(o);
#endif
    fill(state, n);
    return probe(o) + use(n);
}
// Variable arguments: Microsoft x64 spills them to their home slots.
N int total(const void *o, int n, ...) {
    va_list list;
    va_start(list, n);
    int sum = 0;
    for (int i = 0; i < n; i++) sum += use(va_arg(list, int)) + probe(o);
    va_end(list);
    return sum;
}

#ifdef _MSC_VER
struct Guard {
    int id;
    explicit Guard(int i) : id(i) { use(i); }
    ~Guard() { use(id + 100); }
};
// The runtime's exception state, and one of the program's own.
N int caught(const char *s, int n) {
    char text[64];
    int sum = 0;
    fill(text, n);
    try {
        Guard guard(n);
        for (const char *p = text; *p; p++) sum += use(*p) * n;
    } catch (...) {
        sum = probe(s);
    }
    return sum;
}
N int own_state(int n) {
    volatile long long state = -2;
    try {
        Guard guard(n);
        fill(const_cast<long long *>(&state), n);
        return static_cast<int>(state) + use(n);
    } catch (...) {
        return use(1);
    }
}
// XMM registers saved beside an array an index reaches.
N void scaled(const double *o, int n) {
    char text[64];
    double sum = o[0], factor = o[1];
    fill(text, n);
    for (const char *p = text; *p; p++) sum = sum * factor + use(*p);
    double result[2] = {sum, factor};
    fill(result, n);
}
N int filtered(const char *s, int n) {
    char text[64];
    int sum = 0;
    fill(text, n);
    __try {
        for (const char *p = text; *p; p++) sum += use(*p) * n;
    } __except (GetExceptionCode() == EXCEPTION_ACCESS_VIOLATION) {
        sum = probe(s);
    }
    return sum;
}
#else
// The entry value of R15 kept in a local array, which an index reads: no
// save, and nothing restores R15 from it.
N long dumped(const void *o, int i) {
    long regs[8];
    fill(regs, 8);
    asm volatile("movq %%r15, 8(%0)" : : "r"(regs) : "memory");
    return regs[i] + probe(o);
}
// The slot RBX is saved in, handed to a call that may read it, beside an
// index into a local array:
// `long handed(int i) { long a[8]; keep(rbx); fill(a, 1); probe(&kept); return a[i]; }`.
asm(R"(
    .globl handed
    .type handed, @function
handed:
    push %rbx
    sub $64, %rsp
    movslq %edi, %rbx
    mov %rsp, %rdi
    mov $1, %esi
    call fill@PLT
    lea 64(%rsp), %rdi
    call probe@PLT
    mov (%rsp,%rbx,8), %rax
    add $64, %rsp
    pop %rbx
    ret
    .size handed, .-handed
)");
#endif
