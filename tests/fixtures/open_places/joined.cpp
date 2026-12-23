// `joined` tail-calls `asks`, whose three parameters are integers. XMM3 is its
// own parameter `d` on one path and the temporary `d * 2` on the other, R9 a
// leftover of `(int)e`: neither is an argument of the call.
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport) NI
typedef unsigned long long u64;
extern "C" { __declspec(dllexport) volatile int st[100]; __declspec(dllexport) int (*volatile hook)(int, u64, double); }
struct Big { u64 v[4]; };
NI static Big fill(bool a, int b) {
    int s = b * 2; st[57] = 26;
    Big big; big.v[0] = s; big.v[1] = s ^ 3; big.v[2] = 1; big.v[3] = 0;
    return big;
}
NI static float half(u64 a, int b, short c) {
    int s = c * 2;
    for (int i = 0; i < st[7]; i++) s += (int)fill(b == 7, 150).v[1];
    st[4] = s + (int)a * 34;
    return s * 0.5f;
}
EX int asks(unsigned char a, u64 b, short c) {
    int s = hook((int)(c + 556), (u64)(c + 827), (double)(b + 142));
    s += (int)b * 18;
    for (int i = 0; i < st[7]; i++) s += (int)fill((bool)(b + 365), 278).v[1];
    if (st[19] > 4) s -= (int)half((u64)(c + 654), 210, c);
    return s;
}
EX int joined(int a, int b, u64 c, float d, double e) {
    int s = (int)e * 8;
    s += a * 14;
    if (st[82]) s ^= (int)(d * 2);
    st[4] = s;
    return asks((unsigned char)(b + 389), c, (short)(e + 695));
}
