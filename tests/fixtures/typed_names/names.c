// Names of the debug information that would say two things in one text.
#define NI __attribute__((noinline))
int seen;
// Three variables `i`, each in a loop of its own.
NI int loops(int n)
{
    int s = 0;
    for (int i = 0; i < n; i++) s += i * 3;
    for (int i = n; i > 0; i--) s ^= i;
    for (int i = 1; i < n; i += 2) s += i;
    return s;
}
// A variable of the name of the function called.
NI int hides(int a) { int s = loops(a); { int loops = s + 4; seen = loops; } return s; }
// Parameters of the names the text gives values.
NI int named(int v1, int v2) { int r = loops(v1 + 1); int q = loops(v2 + r); int z = loops(q - 2); return r * q + z + v1; }
// The compiler makes a copy of `part` for the constants, and the image has both.
static NI int part(int a, int b, int c) { if (a > 40) seen = b; for (int i = 0; i < b; i++) c ^= c * a + i; return a * b + c; }
int copied(int c) { return part(3, 5, c) + 1; }
int again(int c) { return part(3, 5, c + 2) * 2; }
int source(int a, int b, int c) { return part(a, b, c) - 1; }
