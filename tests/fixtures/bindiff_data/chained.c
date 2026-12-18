/* sk_sum returns early before it needs its callee-saved registers: cl
   /O2 gives that head an unwind row of its own and chains the rows of the
   loop and the epilogue to it. The edit keeps the head's bytes and
   changes only the loop, to code unlike the old loop, and adds forty
   functions that sort after sk_sum (cl lays them out in name order here),
   so no gap between paired functions pairs the old loop with the new. */
__declspec(noinline) int sk_leaf(int v) { return v * 3 + 1; }
__declspec(noinline) int sk_other(int v) { return v ^ 0x55; }

__declspec(dllexport) int sk_sum(int *p, int n)
{
    if (!(p[4] & 1))
        return 0;
    int s = p[5];
    if (n <= 0)
        return s;
    for (int i = 0; i < n; i++)
#ifndef EDIT
    {
        s ^= sk_leaf(p[i] + s);
        s = (s << 5) - s + (s >> 7);
        s ^= 0x2545f491;
        s += (s >> 11) * 0x6b;
        s ^= i << 3;
    }
#else
        s = (sk_other(p[i] - s) * (s | 1)) ^ i;
#endif
    return s;
}

#ifdef EDIT
#define G(K) __declspec(dllexport) int sk_tail_##K(int v) { return sk_leaf(v + K) * K; }
#define G8(K) G(K##0) G(K##1) G(K##2) G(K##3) G(K##4) G(K##5) G(K##6) G(K##7)
G8(1) G8(2) G8(3) G8(4) G8(5)
#endif

__declspec(dllexport) int sk_last(int v) { return sk_other(v) + 2; }
