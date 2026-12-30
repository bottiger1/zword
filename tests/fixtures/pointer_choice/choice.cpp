// One of two pointers, chosen by a condition: of two classes that have nothing
// to do with each other, of a class and its base, of one class, and null.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define APART __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default")))
#define APART __attribute__((noinline))
#endif

struct Cat { long long lives; Cat *next; };
struct Dog { int legs; int tail; Dog *next; };
struct Base { long long id; Base *next; };
struct Side { long long mark; };
struct Both : Base, Side { long long more; };

API Cat *cats = nullptr;
API Dog *dogs = nullptr;
API Base *bases = nullptr;
API Side *sides = nullptr;
API Both *both = nullptr;
API void *kept = nullptr;
API long long seen = 0;

API APART void act(void *p, int k) { seen += (long long)p + k; }
API APART void feed(Cat *p, int k) { seen += (long long)p * k; }

API void two_classes(int k) { act(k & 8 ? (void *)cats : (void *)dogs, 7); }
API void two_fields(Cat *c, Dog *d, int k) { act(k & 8 ? (void *)c->next : (void *)d->next, 7); }
API void two_stored(int k) { kept = k & 8 ? (void *)cats : (void *)dogs; }
API void *two_returned(int k) { return k & 8 ? (void *)cats : (void *)dogs; }
API void given_as_one(int k) { feed(k & 8 ? cats : (Cat *)dogs, 7); }
API void three(int k) { act(k & 8 ? (void *)cats : k & 4 ? (void *)dogs : (void *)bases, 7); }
API void one_further(Cat *c, Dog *d, int k) { act(k & 8 ? (void *)(c + 1) : (void *)d, 7); }
API long long read_as(Cat *c, Dog *d, int k) { return (k & 8 ? c : (Cat *)d)->lives; }
API void first_base(int k) { act(k & 8 ? (void *)both : (void *)bases, 7); }
API void same_class(Cat *c, int k) { act(k & 8 ? c : cats, 7); }
API void or_null(int k) { act(k & 8 ? cats : nullptr, 7); }
