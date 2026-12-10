// Dog overrides weight; Cat and Puppy inherit Dog's. clang++ emits no vtable
// for Dog (its constructor is inlined and its vptr store is dead), so only
// Animal's, Cat's, Puppy's and Robot's tables are in the image. Robot
// overrides Named::name through its secondary base.
#define N __attribute__((noinline))
struct Animal { virtual ~Animal(); virtual int weight(); virtual int speak() = 0; };
Animal::~Animal() {}
int Animal::weight() { return 1; }
struct Dog : Animal { int speak() override { return 2; } int weight() override { return 3; } };
struct Cat : Dog { int speak() override { return 4; } };
struct Puppy : Dog { int speak() override { return 5; } };
struct Named { virtual const char *name(); virtual ~Named(); };
const char *Named::name() { return "named"; }
Named::~Named() {}
struct Robot : Animal, Named { int speak() override { return 6; } const char *name() override { return "robot"; } };
N int call_weight(Animal *a) { return a->weight() + 100; }
N int call_name(Named *n) { return n->name()[0]; }
N Animal *mk(int k) { if (k == 1) return new Cat; if (k == 2) return new Puppy; return new Robot; }
N Named *mkn(int k) { if (k) return new Robot; return new Named; }
