// The key functions of the classes of registry.cpp, whose vtables are emitted here.
struct Dog {
    int age;
    Dog(int a) : age(a) {}
    virtual int bark(int times) { return times + age; }
    virtual ~Dog();
};
extern volatile int gone;
volatile int gone;
Dog::~Dog() { gone = age; }

const void *volatile kept;
extern "C" __attribute__((noipa)) void keep(const void *object) { kept = object; }
struct Animal {
    int legs;
    virtual ~Animal();
};
struct Cat : Animal {
    ~Cat() override;
};
Animal::~Animal() { keep(this); }
Cat::~Cat() { keep(&legs); }
