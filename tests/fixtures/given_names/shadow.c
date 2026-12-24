// A variable of the name of the function called, which a loop changes in its
// place in the frame.
#define NI __attribute__((noinline))
int seen;
NI int count(int n) { return n * 5; }
int looped(int a) { int s = count(a); { int count = s + 4; for (int i = 0; i < a; i++) count += count * i; seen = count; } return s; }
