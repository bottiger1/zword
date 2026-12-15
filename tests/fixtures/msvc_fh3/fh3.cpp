// fh3.cpp: synthetic try/catch shapes for the FH3 tables (/d2FH4-).
typedef int (*fn)(int);
struct Fault { int code; };
struct Guard { fn f; ~Guard() { f(99); } };

extern "C" __declspec(dllexport) int catch_any(fn f, int a, int b) {
    bool same = a == b; int r = 0;
    try { r = f(1); } catch (...) { r = -1; }
    return same ? r : r + 3;
}
extern "C" __declspec(dllexport) int catch_value(fn f, int a, int b) {
    bool same = a == b; int r = 0;
    try { r = f(a); } catch (int e) { r = e + 1; }
    return same ? r : r * 3;
}
extern "C" __declspec(dllexport) int catch_reference(fn f, int a, int b) {
    bool same = a == b; int r = 0;
    try { r = f(a); } catch (const Fault &e) { r = e.code; } catch (...) { r = 9; }
    return same ? r : r - 5;
}
extern "C" __declspec(dllexport) int nested_try(fn f, fn g, int a, int b) {
    bool same = a == b; int r = 0;
    try {
        r += f(1);
        try { r += g(2); } catch (int) { r += f(3); }
        r += f(4);
    } catch (...) { r = -1; }
    return same ? r : -r;
}
extern "C" __declspec(dllexport) int try_in_catch(fn f, fn g, int a, int b) {
    bool same = a == b; int r = 0;
    try { r = f(1); }
    catch (...) {
        try { r = g(2); } catch (...) { r = -2; }
    }
    return same ? r : r + 7;
}
extern "C" __declspec(dllexport) int rethrow_some(fn f, fn g, int a, int b) {
    bool same = a == b; int r = 0;
    try { r = f(1); } catch (int) { g(0); throw; } catch (...) { r = 4; }
    return same ? r : r - 1;
}
extern "C" __declspec(dllexport) int two_exits(fn f, int a, int b) {
    bool same = a == b; int r = 0;
    try { r = f(a); } catch (int e) { if (e > 2) return e * 11; r = e; }
    return same ? r : r + 13;
}
extern "C" __declspec(dllexport) int guarded_object(fn f, int a, int b) {
    bool same = a == b; int r = 0;
    try { Guard gd{f}; r = f(a); } catch (...) { r = 8; }
    return same ? r : r + 2;
}
extern "C" __declspec(dllexport) int plain(fn f, int a) {
    return f(a) + 1;
}
