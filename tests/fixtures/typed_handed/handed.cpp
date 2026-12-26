#ifdef _MSC_VER
#define SHARED extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define SHARED extern "C" __attribute__((noipa))
#endif

// Functions that jump to another one with the arguments they were given.
int total;
#define TEN int a0, int a1, int a2, int a3, int a4, int a5, int a6, int a7, int a8, int a9
#define NEXT int b0, int b1, int b2, int b3, int b4, int b5, int b6, int b7, int b8, int b9
#define REST int c0, int c1, int c2, int c3
#define EARLY a1 * 2 + a2 * 3 + a3 * 5 + a4 * 7 + a5 * 11 + a6 * 13 + a7 * 17 + a8 * 19 + a9 * 23
#define LATER b0 * 29 + b1 * 31 + b2 * 37 + b3 * 41 + b4 * 43 + b5 * 47 + b6 * 53 + b7 * 59 + b8 * 61
#define ALL_TEN a1, a2, a3, a4, a5, a6, a7, a8, a9
#define ALL_NEXT b0, b1, b2, b3, b4, b5, b6, b7, b8

SHARED int take_twenty(TEN, NEXT) { total++; return a0 + EARLY + LATER + b9 * 67; }
SHARED int take_more(TEN, NEXT, REST)
{
    total++;
    return a0 + EARLY + LATER + b9 * 67 + c0 * 71 + c1 * 73 + c2 * 79 + c3 * 83;
}
SHARED int take_eight(int a0, int a1, int a2, int a3, int a4, int a5, int a6, int a7)
{
    total++;
    return a0 + a1 * 2 + a2 * 3 + a3 * 5 + a4 * 7 + a5 * 11 + a6 * 13 + a7 * 17;
}

SHARED int hand_twenty(TEN, NEXT) { return take_twenty(a0 + 1, ALL_TEN, ALL_NEXT, b9); }
SHARED int hand_more(TEN, NEXT, REST)
{
    return take_more(a0 + 1, ALL_TEN, ALL_NEXT, b9, c0, c1, c2, c3);
}

// The last argument is another one on one of the ways to the jump.
SHARED int hand_changed(TEN, NEXT)
{
    if (a1 > 3) { total += a3; b9 = 5; }
    return take_twenty(a0 + 1, ALL_TEN, ALL_NEXT, b9);
}
SHARED int hand_few_changed(int a0, int a1, int a2, int a3, int a4, int a5, int a6, int a7)
{
    if (a1 > 3) { total += a3; a7 = 5; }
    return take_eight(a0 + 1, a1, a2, a3, a4, a5, a6, a7);
}
// And on both.
SHARED int hand_replaced(TEN, NEXT)
{
    b9 = a1 > 3 ? 5 : a2;
    return take_twenty(a0 + 1, ALL_TEN, ALL_NEXT, b9);
}
