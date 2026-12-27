// Constants given to `const` and `volatile` members, and to members of what is. Synthetic names only.
#include <new>
enum Lev{LEV_LOW,LEV_MID=5};
struct Ck{const Lev lv;int z;};
struct Cv{volatile Lev lv;volatile float f;int z;};
struct Cw{const float a;float b;const Lev m;int d;};
struct Cx{const float a;const float b;int d;};
typedef const Lev Set;struct In{Lev lv;float f;int z;};struct Cp{int a;const In in;};struct Ca{const Lev l[2];int z;};struct Vp{volatile In in;int a;};struct Ct{Set l;int z;};
#define EX extern "C" __attribute__((visibility("default")))
#ifdef _MSC_VER
extern "C" int _fltused=0;
#undef EX
#define EX extern "C" __declspec(dllexport)
#endif
#ifdef _MSC_VER
__declspec(noinline) int sink(const void*p){return *(const int*)p;}
#else
__attribute__((noinline,noipa)) int sink(const void*p){return *(const int*)p;}
#endif
EX int k0(int a){Ck t={LEV_LOW,a};return sink(&t)+t.z;}
EX int k1(int a){Ck t={LEV_MID,a};return sink(&t)+t.z;}
EX int k2(int a){Cv t;t.lv=LEV_LOW;t.f=0;t.z=a;return sink(&t)+t.z;}
EX int k3(int a){Cw t={1.0f,2.0f,LEV_MID,7};return sink(&t)+a;}
EX int k4(int a){Cw t={0.0f,1.0f,LEV_LOW,7};return sink(&t)+a;}
EX int k5(int a){Cx t={0.0f,1.0f,7};return sink(&t)+a;}
EX Cw*k6(Cw*p){return new(p)Cw{1.0f,2.0f,LEV_MID,7};}
EX Cw*k7(Cw*p){return new(p)Cw{0.0f,1.0f,LEV_LOW,7};}
EX Ck*k8(Ck*p){return new(p)Ck{LEV_LOW,0};}
EX Ck*k9(Ck*p){return new(p)Ck{LEV_MID,1};}
EX Cx*k10(Cx*p){return new(p)Cx{1.0f,1.0f,7};}
EX Cx*k11(Cx*p){return new(p)Cx{0.0f,0.0f,7};}
EX Cp*k12(Cp*p){return new(p)Cp{1,{LEV_MID,1.0f,7}};}
EX Ca*k13(Ca*p){return new(p)Ca{{LEV_MID,LEV_MID},7};}
EX int k14(Vp*p){p->in.lv=LEV_MID;p->in.f=1.0f;p->in.z=0;return p->a;}
EX Ct*k15(Ct*p){return new(p)Ct{LEV_MID,7};}
EX int k16(int a){const In t={LEV_MID,1.0f,a};return sink(&t)+a;}
EX int k17(int a){volatile In t;t.lv=LEV_MID;t.f=1.0f;t.z=a;return sink((const void*)&t)+a;}
EX int k18(In*p){p->lv=LEV_MID;p->f=1.0f;p->z=7;return 0;}
volatile In gone;In open_;
EX int k19(int a){gone.lv=LEV_MID;gone.f=1.0f;gone.z=a;return a;}
EX int k20(volatile In*p){p->lv=LEV_MID;p->f=1.0f;p->z=7;return 0;}
EX int k21(int a){open_.lv=LEV_MID;open_.f=1.0f;open_.z=a;return a;}
