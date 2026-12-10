// Twenty classes override Base::f: more than a virtual call's note lists.
#define N __attribute__((noinline))
struct Base { virtual ~Base(); virtual int f(); };
Base::~Base() {}
int Base::f() { return 0; }
struct D0 : Base { int f() override; };
int D0::f() { return 1; }
struct D1 : Base { int f() override; };
int D1::f() { return 2; }
struct D2 : Base { int f() override; };
int D2::f() { return 3; }
struct D3 : Base { int f() override; };
int D3::f() { return 4; }
struct D4 : Base { int f() override; };
int D4::f() { return 5; }
struct D5 : Base { int f() override; };
int D5::f() { return 6; }
struct D6 : Base { int f() override; };
int D6::f() { return 7; }
struct D7 : Base { int f() override; };
int D7::f() { return 8; }
struct D8 : Base { int f() override; };
int D8::f() { return 9; }
struct D9 : Base { int f() override; };
int D9::f() { return 10; }
struct D10 : Base { int f() override; };
int D10::f() { return 11; }
struct D11 : Base { int f() override; };
int D11::f() { return 12; }
struct D12 : Base { int f() override; };
int D12::f() { return 13; }
struct D13 : Base { int f() override; };
int D13::f() { return 14; }
struct D14 : Base { int f() override; };
int D14::f() { return 15; }
struct D15 : Base { int f() override; };
int D15::f() { return 16; }
struct D16 : Base { int f() override; };
int D16::f() { return 17; }
struct D17 : Base { int f() override; };
int D17::f() { return 18; }
struct D18 : Base { int f() override; };
int D18::f() { return 19; }
struct D19 : Base { int f() override; };
int D19::f() { return 20; }
N int call_f(Base *b) { return b->f() + 100; }
N Base *make(int i) {
    switch (i) {
    case 0: return new D0;
    case 1: return new D1;
    case 2: return new D2;
    case 3: return new D3;
    case 4: return new D4;
    case 5: return new D5;
    case 6: return new D6;
    case 7: return new D7;
    case 8: return new D8;
    case 9: return new D9;
    case 10: return new D10;
    case 11: return new D11;
    case 12: return new D12;
    case 13: return new D13;
    case 14: return new D14;
    case 15: return new D15;
    case 16: return new D16;
    case 17: return new D17;
    case 18: return new D18;
    case 19: return new D19;
    default: return new Base;
    }
}
