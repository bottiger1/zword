// Rows of a program's own that code uses as constructors and destructors use a vtable. Built by build.sh; see README.md.
#include <cxxabi.h>
#include <new>
#include <typeinfo>
#include "proofs.h"

struct Device;
typedef void (*Call)(Device *);
struct Device {
    const Call *calls;
    long long port;
};
struct Row {
    long long flags;
    const std::type_info *type;
    Call calls[2];
};
// None of these three has a virtual function.
struct Serial {
    int rate;
};
struct Quota {
    int most;
};
struct First {
    long long a[2];
};
struct Second {
    long long b[2];
};
struct Pair : First, Second {};
struct Lamp {
    int on;
    NOINLINE Lamp() : on(1) { note(this); }
    virtual ~Lamp();
};
struct Torch : Lamp {
    ~Torch() override;
};
NOINLINE Lamp::~Lamp() { note(this); }
NOINLINE Torch::~Torch() { note(this); }

// Two functions of one row, each of which stores the row's address, as a class's two destructors do.
extern const Row serial, quota, pairs[2], torch;
API void open_serial(Device *device) {
    device->calls = serial.calls;
    device->port = 1;
}
API void close_serial(Device *device) {
    device->calls = serial.calls;
    device->port = 0;
}
const Row serial = {0, &typeid(Serial), {open_serial, close_serial}};
API void setup_serial(Device *device) {
    device->calls = serial.calls;
    device->port = 80;
}

// A row that holds the runtime's own function for a pure virtual one.
API void idle(Device *) { note((void *)&quota); }
API void busy(Device *) { note((void *)&torch); }
const Row quota = {0, &typeid(Quota), {idle, (Call)abi::__cxa_pure_virtual}};
API void setup_quota(Device *device) {
    device->calls = quota.calls;
    device->port = 2;
}

// Two rows of one class with bases, sixteen bytes apart as their numbers say.
const Row pairs[2] = {{0, &typeid(Pair), {idle, busy}}, {-16, &typeid(Pair), {busy, idle}}};
API void setup_pair(Device *devices) {
    devices[0].calls = pairs[0].calls;
    devices[0].port = 3;
    devices[1].calls = pairs[1].calls;
    devices[1].port = 4;
}

// A device in the memory that held an object of a base of the row's class.
const Row torch = {0, &typeid(Torch), {idle, busy}};
API void reuse(void *memory) {
    Lamp *lamp = new (memory) Lamp;
    lamp->~Lamp();
    note(new (memory) Device{torch.calls, 5});
}
API void *make_torch() { return new Torch; }
