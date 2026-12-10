// A try/catch on each arm of an if: both handlers set r, and the join
// returns r * 3. clang++ -O2 keeps r in rbx: each landing pad computes
// e + 1 or e + 2 there and goes on through the shared __cxa_end_catch
// block into the body. cleanup_only's pads hand the exception object on
// to a shared cleanup that resumes unwinding with it.
#define N __attribute__((noinline))
N int may_throw(int x);
struct Guard { int *p; N ~Guard(); };
N int arms(int c, int x) {
    int r;
    if (c) { try { r = may_throw(x); } catch (int e) { r = e + 1; } }
    else   { try { r = may_throw(x + 1); } catch (long e) { r = (int)e + 2; } }
    return r * 3;
}
N int cleanup_only(int x) {
    int v = 0;
    Guard g{&v};
    int a = may_throw(x);
    Guard h{&a};
    int b = may_throw(a);
    return a + b;
}
