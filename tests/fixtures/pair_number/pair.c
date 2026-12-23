// Results in RAX and XMM0, and in XMM0 and XMM1, whose numbers the compiler
// loads from read-only data.
struct mixed { long count; double rate; };
struct pair { double low, high; };
struct mixed fixed_rate(long count) { return (struct mixed){ count * 3, 1.5 }; }
struct mixed scaled(long count, double rate) { return (struct mixed){ count * 3, rate * 2.5 }; }
struct pair bounds(double low) { return (struct pair){ low + 1.25, 2.5 }; }
