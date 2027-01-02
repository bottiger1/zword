// Calls through a table whose object is the first parameter of the caller.
// See README.md. Never run.
#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define EX extern "C" __attribute__((noinline))
#endif
typedef unsigned long long u64;

struct Gear {
    virtual int teeth();
    virtual void turn(double by);
    virtual void fit(u64 size);
};
// A C table: its functions do not take the structure.
struct Table {
    void (*start)();
    void (*at)(double);
};
struct Machine { const Table *table; };
extern "C" {
#ifdef _MSC_VER
__declspec(dllexport) u64 kept[8];
__declspec(dllexport) int _fltused = 0;
#else
u64 kept[8];
#endif
}

EX int count(Gear *gear) { return gear->teeth(); }
EX void twist(Gear *gear) { gear->turn(2.5); }
EX void fit_one(Gear *gear) { gear->fit(1); }
EX void start(Machine *machine) { machine->table->start(); }
EX void start_at(Machine *machine) { machine->table->at(2.5); }
// The first register holds no object of the call.
EX void start_second(u64, Machine *machine) { machine->table->start(); }
EX void start_kept(u64 at, Machine *machine) { kept[0] = at; machine->table->start(); }
