// Locals of blocks and of inlined functions in the same bytes of the frame. No name of one function
// or variable is another's; the last argument of `tag` says which variable the first points to.
typedef long long ll; typedef unsigned char u8;
#define NI __declspec(noinline)
#define X extern "C" __declspec(dllexport)
struct Lock{int owner;short depth;signed char tag;u8 u;ll stamp;}; struct Pos{int x,y,z,id;}; struct Neg{int a,b,c,d;};
volatile ll G; volatile int I;
NI void lk(Lock*l,int n){l->owner=n;l->depth=(short)-n;l->tag=(signed char)n;l->u=(u8)n;l->stamp=n*3ll;G++;}
NI ll un(const Lock&l){G+=l.stamp;return l.owner+l.depth;}
NI void ps(Pos*p,int n){p->x=n;p->y=2;p->z=1;p->id=n;G^=n;}
NI ll ng(Neg*p){G+=p->a;return p->b-p->d;}
__forceinline ll inA(int n){Neg other;other.a=n;other.b=n+1;other.c=7;other.d=9;ll r=ng(&other);return r+other.c;}
__forceinline ll inB(int n){Lock second;lk(&second,n);second.depth=3;return un(second)+second.tag;}
X ll r_type(int n){ll r=0;{Lock first;lk(&first,n);r=un(first)+first.tag;}r+=inA(n);return r;}
X ll r_same(int n){ll r=0;{Lock first;lk(&first,n);r=un(first)+first.tag;}r+=inB(n+1);return r;}
X ll r_before(int n){ll r=inA(n);{Pos spot;ps(&spot,n);r+=(ll)spot.y+spot.id;}return r+inB(n);}
X ll r_if(int n){if(n>4){Pos spot;ps(&spot,n);return spot.id+(ll)spot.x;}return inA(n)+un(Lock{n,(short)n,3,4,5});}
X ll r_two(int n){ll r=0;{Lock first;lk(&first,n);r+=first.stamp;}{Pos spot;ps(&spot,n);r+=spot.id;}return r+inA(n);}
struct Big{ll p,q;int r,s;};
NI void tag(Big*b,int n){G+=n;b->p+=n;}
// One frame register, `rbp`, that the unwind codes do not name (cl /O1).
X ll r_tags(int n){ll r=0;Lock whole;whole.owner=1;whole.stamp=2;{Big one;one.p=11;one.q=12;one.s=13;tag(&one,101);r+=one.s;tag(&one,101);}{Big two;tag(&two,102);Big three=two;three.r=31;three.s=32;tag(&three,103);r+=three.r;}{Big four;four.q=41;four.r=42;tag(&four,104);r+=four.q;}lk(&whole,n);return r;}
// Named as the text names its own values.
X ll r_named(int n){Lock v2;lk(&v2,n);Pos end;ps(&end,n);return un(v2)+end.id;}
// An unnamed temporary beside the local of another block, and before one of the function's own scope.
X ll r_temp(int n){ll r=0;if(n>3){r+=un(Lock{n,2,3,4,5});}else{Pos spot;ps(&spot,n);r+=spot.id;}return r;}
X ll r_late(int n){ll r=un(Lock{n,2,3,4,5});Pos late;ps(&late,n);r+=late.id;return r;}
// An `int` whose address a call takes, beside a temporary of its size; and none whose address one takes.
NI ll ui(const int&p,int n){G+=n;return p+n;}
X ll r_bound(int n){ll r=0;if(n>3){r+=ui(n*3,1);}else{int box=n+2;r+=ui(box,2);r+=box;}return r;}
X ll r_plain(int n){int sum=0;for(int i=0;i<n;i++){sum+=i*3;}if(n>3){sum+=(int)ui(n*3,1);}else{int odd=ng(0)&1;sum+=odd*odd;}return sum;}
