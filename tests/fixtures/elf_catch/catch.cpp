// Try blocks and catch clauses for the exception-region tests.
namespace std {
class exception {
public:
    virtual ~exception() noexcept;
};
} // namespace std

namespace zoo {
struct Animal {
    int legs;
    virtual ~Animal() {}
};
struct Dog : Animal {
    int tricks;
};
} // namespace zoo

struct Failure {
    int code;
};

__attribute__((noinline)) int risky(int value) {
    if (value < 0)
        throw Failure{value};
    if (value == 7)
        throw zoo::Dog();
    if (value == 9)
        throw "nine";
    return value * 3;
}

__attribute__((noinline)) void note(int *counter, int value) {
    counter[1] += value;
}

// One try block with three clauses, the last catching every type.
extern "C" int three_clauses(int value, int *counter) {
    int result = 0;
    try {
        result = risky(value);
        note(counter, result);
    } catch (const zoo::Animal &animal) {
        note(counter, animal.legs);
        return -2;
    } catch (const char *message) {
        note(counter, message[0]);
        return -3;
    } catch (...) {
        return -4;
    }
    note(counter, 100);
    return result;
}

// A try block inside another.
extern "C" int nested(int value, int *counter) {
    try {
        note(counter, 1);
        try {
            note(counter, risky(value));
        } catch (const Failure &failure) {
            note(counter, failure.code);
            throw;
        }
        note(counter, 2);
    } catch (const std::exception &) {
        return -5;
    }
    return 0;
}

// A function-try-block.
extern "C" int whole(int value, int *counter) try {
    note(counter, risky(value));
    return 1;
} catch (const Failure &) {
    return -6;
}

// Cleanups of objects in the frame, the inner one's going on in the
// outer one's.
struct Guard {
    int *where;
    ~Guard();
};

__attribute__((noinline)) Guard::~Guard() {
    where[0] += 1;
}

extern "C" int guarded(int value, int *counter) {
    Guard outer{counter};
    note(counter, risky(value));
    {
        Guard inner{counter + 2};
        note(counter, risky(value + 1));
    }
    return counter[1];
}

// One catch clause, the try block a single statement.
extern "C" int single(int value, int *counter) {
    int result;
    try {
        result = risky(value);
    } catch (const Failure &failure) {
        result = failure.code;
    }
    note(counter, result);
    return result;
}

// A catch of every type alone, whose handler returns.
extern "C" int any(int value, int *counter) {
    int result;
    try {
        result = risky(value);
    } catch (...) {
        return -7;
    }
    note(counter, result);
    return result;
}

// A handler that rethrows what it caught.
extern "C" int again(int value, int *counter) {
    int result;
    try {
        result = risky(value);
    } catch (...) {
        note(counter, -8);
        throw;
    }
    return result;
}

// A handler that reads through a pointer parameter, as the body does.
extern "C" unsigned long reads(unsigned long *values, int value) {
    unsigned long result = values[value & 3];
    try {
        result += risky(value);
    } catch (...) {
        return values[2];
    }
    return result + values[1];
}
