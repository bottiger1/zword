// An unnamed temporary in the bytes of a named local, in units of g++ -O0 that do not say it:
// hard_o0.so with the stack protector on by -fhardened, part_o0.so with ATT optimizing `o_void`.
#include <initializer_list>
typedef long long ll;
#define NI extern "C" __attribute__((noipa))
struct Lock{int owner;short depth;char tag,u;ll stamp;ll more[3];};
volatile ll G;
NI void lk(Lock*l,int n){l->owner=n;l->stamp=n*3ll;G+=n;}
NI ll un(const Lock&l){G+=l.stamp;return l.owner+l.depth;}
extern "C" ll t_block(int n){ll r=0;{Lock first;lk(&first,n);r=first.stamp;}r+=un(Lock{n+1,2,3,4,77});return r;}
extern "C" ll t_own(int n){ll r=0;Lock first;lk(&first,n);r=first.stamp;r+=un(Lock{n+1,2,3,4,77});return r;}
ATT void o_void(){{Lock first;lk(&first,5);first.depth=6;}un(Lock{8,2,3,4,77});}
extern "C" ll c_cplx(int n){ll r=0;{_Complex double cz;__real__ cz=n;__imag__ cz=3;r+=(ll)__real__ cz;}{_Complex double cy;__real__ cy=n+2;__imag__ cy=9;r+=(ll)__imag__ cy;}r+=un(Lock{n,2,3,4,77});return r;}
struct V{volatile int a;};
extern "C" int t_atom(int n){int s=0;{int first=n;__atomic_add_fetch(&first,3,5);s+=first;}un(Lock{n,2,3,4,77});s+=((const V&)V{n+7}).a;return s;}
ATT int o_atom(int n){int s=0;{volatile int first=n;__atomic_add_fetch(&first,3,5);s+=first;}un(Lock{n,2,3,4,77});s+=((const V&)V{n+7}).a;return s;}
extern "C" void (*gf)();
void (*gf)();
volatile int gn,gm;
ATT void o_vol(){gm=((const V&)V{gn+7}).a;gf();{volatile int first=gn;gm=first;}gm=3;}
extern "C" ll t_list(int n){ll r=0;{Lock first;first.owner=n;lk(&first,n);r=first.stamp;}{int r2=n;r+=r2;for(auto&&l:{Lock{n,2,3,4,77}})r+=un(l);}return r;}
extern "C" int t_vol(int n){int r=0;{volatile int first=(int)un(Lock{n,2,3,4,77});gn=n;r=first;}return r;}
