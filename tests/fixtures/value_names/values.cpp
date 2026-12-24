// A program whose own names are those zword gives values (`v1`) and stack
// slots (`local_18`).
#ifdef _MSC_VER
#define KEPT __declspec(noinline) __declspec(dllexport)
#define ALONE static __declspec(noinline)
extern "C" int _fltused = 0;
extern "C" int __stdcall _DllMainCRTStartup(void *, unsigned, void *) { return 1; }
#else
#define KEPT __attribute__((noinline))
#define ALONE static __attribute__((noinline))
#endif

struct item { int count, v1; item *next; };
struct v6 { float x, y; };
typedef item v5;
enum kind { v7 = 2, v8 = 9, other = 4 };
typedef int (*callee)(int);

int v1, v2, seen;
callee hook;
item first;
v6 second;

KEPT int work(int n) { return n * 5 - seen; }
KEPT int v3(int n) { return n + seen; }
KEPT int v4(int n) { return n * seen; }
KEPT v5 *get(int n) { return n > 2 ? &first : first.next; }
KEPT v6 *point(int n) { return n > 2 ? &second : (v6 *)first.next; }
KEPT kind sort(int n) { return (kind)(n + seen); }

// Stores to v1 and v2, the results of calls beside them.
KEPT int stores(int n) {
    int one = work(n);
    v1 = one;
    int two = work(one * 2);
    v2 = two;
    return two * one;
}

// The addresses of v3 and v4, and a call of v3.
KEPT int functions(int n) {
    int one = work(n);
    hook = v3;
    int two = work(one);
    if (two > 3) hook = v4;
    int three = v3(two);
    int four = work(three);
    return four * three + one * two;
}

KEPT int enumerators(int n) {
    kind k = sort(n);
    int one = work(n);
    int two = work(one);
    int three = work(two);
    int four = work(three);
    int five = work(four);
    int six = work(five);
    seen = one * two + three * four;
    if (k == v7) return five;
    if (k == v8) return six;
    return five * six;
}

KEPT int types(int n) {
    int one = work(n);
    v6 *at = point(one);
    int two = work(one + 1);
    int three = work(two);
    int four = work(three);
    v5 *it = get(four);
    int five = work(it->count);
    it->next->v1 = five;
    at->x = 2.0f;
    return one * five + two * three;
}

// No name of the program but members and strings.
KEPT const char *apart(int n) {
    first.v1 = work(n);
    return first.v1 > 3 ? "v1 and v2" : "v3";
}

ALONE int local_18(int n) { return n * 7 + seen; }
ALONE int local_1c(int n) { return n * 5 + seen; }
ALONE int local_20(int n) { return n * 3 + seen; }
ALONE int local_24(int n) { return n * 9 + seen; }

KEPT int slots(int n) {
    volatile int a = n, b = n + 1, c = n + 2;
    a = local_18(b);
    b = local_1c(c);
    c = local_20(a);
    return local_24(a + b + c);
}
