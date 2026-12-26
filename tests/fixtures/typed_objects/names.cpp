// names.cpp: calls of functions with every kind of name C++ has, behind a read of the memory they change. `BAR` keeps the read in
// front of the call, so the value is the one before it.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport)
extern "C" void _ReadWriteBarrier(void);
#pragma intrinsic(_ReadWriteBarrier)
#define BAR() _ReadWriteBarrier()
extern "C" long _InterlockedExchangeAdd(long volatile*,long);
#pragma intrinsic(_InterlockedExchangeAdd)
#define XADD(p,k) _InterlockedExchangeAdd((long volatile*)(p),(k))
#else
#define NI __attribute__((noinline))
#define EX extern "C" __attribute__((visibility("default")))
#define BAR() __asm__ volatile("":::"memory")
#define XADD(p,k) __sync_fetch_and_add((p),(k))
#endif
typedef unsigned u32; typedef unsigned long long u64;
extern "C" int _fltused; int _fltused_=0; u32 total=5;
template<class T> struct Box{T v;u32 n;};
template<class T> struct Outer{u32 n;template<class U> NI u32 put(U k);template<class U> static NI u32 sput(void*p,U k);NI u32 virt(int k);};
template<class T> template<class U> NI u32 Outer<T>::put(U k){BAR();n+=(u32)k*sizeof(T);return total+=n;}
template<class T> template<class U> NI u32 Outer<T>::sput(void*p,U k){BAR();*(u32*)p+=sizeof(k);return total+=3;}
struct C{u32 n;u32 m;
 NI u32 operator,(int k){BAR();n+=k;return total+=n;}
 NI u32 operator->*(int k){BAR();n^=k;return total+=n;}
 NI u32 operator&&(int k){BAR();n^=k;return total+=n;}
 NI u32 operator<(int k){BAR();n+=k;return total+=n;}
 NI u32 operator>>(int k){BAR();n+=k;return total+=n;}
 NI u32 operator!(){BAR();n+=1;return total+=n;}
 NI u32 operator~(){BAR();n+=1;return total+=n;}
 NI u32 operator*(){BAR();n+=1;return total+=n;}
 NI u32 operator&(){BAR();n+=1;return total+=n;}
 NI u32 operator-(){BAR();n+=1;return total+=n;}
 NI u32 operator++(){BAR();n+=1;return total+=n;}
 NI u32 operator--(int){BAR();n-=1;return total+=n;}
 NI u32 operator=(int k){BAR();n=k;return total+=n;}
 NI u32 operator==(int k){BAR();n+=k;return total+=n;}
 NI operator u32*(){BAR();n+=9;return &total;}
 NI operator bool(){BAR();n+=9;return total>5;}
 NI u32 operator()(int k){BAR();n+=k;return total+=n;}
 NI u32 operator[](int k){BAR();n+=k;return total+=n;}
};
NI u32 operator""_km(unsigned long long k){BAR();return total+=(u32)k;}
template<class T> NI u32 bump(void*p,T k){BAR();*(u32*)p+=sizeof(k);((u32*)p)[2]^=5;return total+=3;}
template<bool B> NI u32 cmpt(void*p,int k){BAR();*(u32*)p+=k;return total+=B+3;}
#define P(name,E) EX u32 name(void*p,int k){C*c=(C*)p;u32 a=*(u32*)p;BAR();u32 b=(u32)(E);return b%7+a;} \
 EX u32 name##_b(void*p,int k){C*c=(C*)p;u32 a=*(u32*)p;BAR();u32 b=(u32)(E);return b-a;}
P(o1,(*c,k)) P(o2,((*c)->*k)) P(o3,(*c&&k)) P(o4,(*c<k)) P(o5,(*c>>k)) P(o6,!*c) P(o7,~*c) P(o8,**c) P(o9,c->operator&())
P(p1,-*c) P(p2,++*c) P(p3,(*c)--) P(p4,(*c=k)) P(p5,(*c==k)) P(p6,*(u32*)*c) P(p7,(bool)*c) P(p8,(*c)(k)) P(p9,(*c)[k])
P(q1,bump<Box<Box<int> > >(p,Box<Box<int> >())) P(q2,(cmpt<(3>2)>(p,k))) P(q3,((Outer<Box<Box<int> > >*)p)->put(k)) P(q4,(Outer<Box<Box<int> > >::template sput<Box<int>*>(p,0)))
P(q5,(bump<int*>(p,0))) P(q6,(bump<int(*)(int)>(p,0))) P(q7,(bump<int C::*>(p,0)))
typedef u32(*FN)(void*,int); FN gf; struct V{FN f[4];};
P(r1,gf(p,k)) P(r2,((V*)p)->f[3](p,k)) P(r3,(*(FN*)((char*)p+(k<<3)))(p,k)) P(r4,((FN)(*(u64*)((char*)p+16)))(p,k))
P(s1,XADD(&total,k)) P(s2,XADD((u32*)p+3,k)) P(s3,XADD((int*)p,k))
NI u32 many(void*p,int a,int b,int c,int d,int e,int f,int g,int h,int i,int j){BAR();*(u32*)p+=a;return total+=a+b*2+c*3+d*4+e*5+f*6+g*7+h*8+i*9+j*10;}
P(m1,many(p,k,2,3,4,5,6,7,8,9,10))
EX u32 m2(int*p,int k){int a=p[1];BAR();int b=p[2];BAR();return many(p,k,2,3,4,5,6,7,a,b,p[3]);}
EX u32 m3(int*p,int k){int a=p[0];BAR();many(p,k,2,3,4,5,6,7,8,9,a);return a;}
EX u32 m4(signed char*p,int k){signed char a=p[1];BAR();return many(p,k,2,3,4,5,6,7,a,(unsigned char)a,(short)a);}
// Letters outside ASCII, and strings that look like code.
u32 größe=3;
struct Kürbis{u32 länge;u32 n;};
NI u32 zähle(void*p,int k){BAR();*(u32*)p+=k;return total+=k;}
NI u32 say(const char*s){BAR();return total+=s[0];}
NI u32 sayw(const wchar_t*s){BAR();return total+=s[0];}
EX u32 text_a1(void*p,int k){u32 a=*(u32*)p;BAR();u32 b=zähle(p,k);return b%7+a;}
EX u32 text_a2(void*p,int k){u32 a=*(u32*)p;BAR();return zähle(p,a);}
EX u32 text_a3(Kürbis*p,int k){u32 a=p->länge;BAR();return zähle(p,a+k);}
EX u32 text_a4(void*p,int k){u32 a=*(u32*)p;BAR();größe=a;return k;}
EX u32 text_a5(void*p){u32 a=*(u32*)p;BAR();return say("v1 größe (\"")+a;}
EX u32 text_a6(void*p){u32 a=*(u32*)p;BAR();return sayw(L"v1 (")+a;}
EX u32 text_a7(void*p){u32 a=*(u32*)p;BAR();return say("\\")+a;}
EX u32 text_a8(void*p){u32 a=*(u32*)p;BAR();return say("// v1 /*")+a;}
EX u32 text_a9(void*p){u32 a=*(u32*)p;BAR();return say("'\"'")+a;}
EX u32 text_b1(void*p){u32 a=*(u32*)p;BAR();return say("(")*'('+a;}
EX u32 text_b2(void*p){u32 a=*(u32*)p;BAR();return say("x??/\" v1 (")+a;}
EX u32 text_b3(void*p){u32 a=*(u32*)p;BAR();return say("tab\tv1\nv1(\x01\xff")+a;}
EX u32 text_b4(void*p){u32 a=*(u32*)p;BAR();if(say("*/ (")==a)return 7;return 3;}
// A name whose print ends in no letter: a conversion to a pointer or a reference, and `é`.
u32 names[8]={3,1,4,1,5,9,2,6};
struct Name{u32 uses;u32 at;float w;
 NI operator const u32*(){at+=2;return names+(++uses&3);}
 NI operator u32&(){at+=2;return names[++uses&3];}};
NI u32 qualité(u32*p,int k){total^=k;return *p+=k;}
EX u32 name_1(Name*n){u32 a=n->uses;const u32*s=*n;return *s-a;}
EX u32 name_2(Name*n){u32 a=n->uses;u32&s=*n;return s-a;}
EX u32 name_3(u32*p,int k){u32 a=*p;return qualité(p,k)-a;}
EX u32 name_4(u32*p,int k){u32 a=*p;u32 b=qualité(p,k);p[1]=b;return b%7+a;}
EX u32 name_5(void*p,int k){u32 a=*(u32*)p;return qualité((u32*)p,k)*3-a;}
EX u32 name_6(void*p){u32 a=*(u32*)p;const u32*s=*(Name*)p;return *s-a;}
EX u32 name_7(void*p){u32 a=*(u32*)p;u32&s=*(Name*)p;return s*3-a;}
