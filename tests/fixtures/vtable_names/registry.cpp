// Data with the shape of an Itanium vtable: a number, a type_info and functions. Built by build.sh; see README.md.
#include <typeinfo>
#define API extern "C" __attribute__((visibility("default"))) __attribute__((noinline))
#define NOINLINE __attribute__((noinline))
extern "C" void keep(const void *object); // registry_dog.cpp
typedef void *(*Make)();
struct Row {
    long long flags;
    const std::type_info *type;
    Make make[2];
};
struct Reader {
    const Make *entries;
    long long count;
};

// No virtual function, so no vtable.
struct Config {
    int port;
};
struct Limits {
    int max;
};
// A vtable of its own beside its row.
struct Dog {
    int age;
    Dog(int a) : age(a) {}
    virtual int bark(int times) { return times + age; }
    virtual ~Dog();
};
API void *make_config() { return new Config{80}; }
API void *make_limits() { return new Limits{9}; }
API void *make_dog() { return new Dog(3); }
API void *copy_dog() { return new Dog(4); }

extern const Row rows[4];
const Row rows[4] = {{0, &typeid(Config), {make_config, make_config}},
                     {-16, &typeid(Limits), {make_limits, make_limits}},
                     {0, &typeid(Dog), {make_dog, copy_dog}},
                     {-16, &typeid(Dog), {copy_dog, make_dog}}};

const Make *volatile chosen;
API void choose_config() { chosen = rows[0].make; }
API void choose_limits() { chosen = rows[1].make; }
API void choose_dog() { chosen = rows[2].make; }
// At the start of an object, as a constructor stores a vtable's address.
API void read_config(Reader *reader) {
    reader->entries = rows[0].make;
    reader->count = 2;
}
API void read_dog(Reader *reader) {
    reader->entries = rows[2].make;
    reader->count = 2;
}
API Reader *new_reader() { return new Reader{rows[2].make, 2}; }
// Two of one class in one object, sixteen bytes apart, as their numbers say.
API void read_both(Reader *readers) {
    readers[0].entries = rows[2].make;
    readers[1].entries = rows[3].make;
}
API const char *name_of(int row) { return rows[row].type->name(); }

// A class and a class derived from it, with rows for the derived one.
struct Animal {
    int legs;
    NOINLINE Animal() : legs(4) { keep(this); }
    virtual ~Animal();
};
struct Cat : Animal {
    ~Cat() override;
};
API void enter(Reader *reader);
API void leave(Reader *reader);
extern const Row cats[1];
const Row cats[1] = {{0, &typeid(Cat), {(Make)enter, (Make)leave}}};
// One of the row's functions stores the row, as a destructor stores its vtable's address; the next one does not.
API void enter(Reader *reader) {
    reader->entries = cats[0].make;
    keep(reader);
}
API void leave(Reader *reader) { keep(reader->entries); }
// The reader has the place on the stack the animal had.
API void use_animal_then_reader() {
    {
        Animal animal;
        keep(&animal);
    }
    {
        Reader reader{cats[0].make, 1};
        keep(&reader);
    }
}
