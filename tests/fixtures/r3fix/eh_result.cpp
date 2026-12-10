// Each handler sets r to a call's result and goes on through the shared
// __cxa_end_catch block into the body, which returns r * 3. clang++ -O2
// keeps r in rbx: the shared block copies the result there from rax
// before __cxa_end_catch, whose own rax (it returns nothing) the body
// never reads.
#define N __attribute__((noinline))
N int may_throw(int x);
N int f(int x);
N int callres(int c, int x) {
    int r;
    if (c) { try { r = may_throw(x); } catch (int e) { r = f(e); } }
    else   { try { r = may_throw(x + 1); } catch (long e) { r = f((int)e); } }
    return r * 3;
}
