/* Jump table dispatches for the switch_shapes fixture (see README.md), in
   the shapes GCC, Clang and MSVC emit around a bounds check, written in
   assembly so the instructions are exactly these. */

#if defined(_WIN32)
/* Win64: the first two arguments arrive in rcx and rdx. */
#define A0 "ecx"
#define A0Q "rcx"
#define A1 "edx"
#define A1Q "rdx"
/* PE tables stay in .text: COFF has no relocation for the difference of
   two symbols in different sections. */
#define TABLE ".p2align 2\n"
#define CODE ""
#else
#define A0 "edi"
#define A0Q "rdi"
#define A1 "esi"
#define A1Q "rsi"
#define TABLE ".section .rodata\n.p2align 2\n"
#define CODE ".text\n"
#endif

#define FUNCTION(name, body)                                                  \
    __asm__(".intel_syntax noprefix\n.text\n.p2align 4\n" #name ":\n" body \
            ".att_syntax prefix\n");

/* Case `k` of table `t`: return k + 10 (after `leave`, when given). */
#define CASE(t, k, leave) #t "_c" #k ": mov eax, " #k " + 10\n" leave "ret\n"
#define ROW(t, k) ".long " #t "_c" #k " - " #t "_T\n"

int sw_gap(int);
int sw_shift(int, int);
int sw_shift_unaligned(int, int);
int sw_o0(int);
int sw_below(int);
int sw_memory(void *, int);
int sw_wrapped(int);
int refuse_flags(int, int);
int refuse_overwrite(int, int);
int devirt(void *);
int known(void *);
int sw_joined(int, int);

/* A flag-preserving frame instruction between the bounds check and its
   branch (shrink-wrapping), the index zero-extended after the guard. */
FUNCTION(sw_gap,
         "push rbp\n"
         "cmp " A0 ", 3\n"
         "mov rbp, rsp\n"
         "ja sw_gap_d\n"
         "mov " A0 ", " A0 "\n"
         "lea r8, [rip + sw_gap_T]\n"
         "movsxd rax, dword ptr [r8 + " A0Q "*4]\n"
         "add rax, r8\n"
         "jmp rax\n"
         CASE(sw_gap, 0, "pop rbp\n") CASE(sw_gap, 1, "pop rbp\n")
         CASE(sw_gap, 2, "pop rbp\n") CASE(sw_gap, 3, "pop rbp\n")
         "sw_gap_d: mov eax, -1\npop rbp\nret\n"
         TABLE "sw_gap_T:\n" ROW(sw_gap, 0) ROW(sw_gap, 1) ROW(sw_gap, 2)
         ROW(sw_gap, 3) CODE)

/* `switch (x >> 3)` guarded on x: the index is shifted before the bounds
   check of the unshifted value, 0x1f = 4 * 8 - 1. */
FUNCTION(sw_shift,
         "mov eax, " A1 "\n"
         "shr eax, 3\n"
         "cmp " A1 ", 0x1f\n"
         "ja sw_shift_d\n"
         "lea r8, [rip + sw_shift_T]\n"
         "movsxd rax, dword ptr [r8 + rax*4]\n"
         "add rax, r8\n"
         "jmp rax\n"
         CASE(sw_shift, 0, "") CASE(sw_shift, 1, "") CASE(sw_shift, 2, "")
         CASE(sw_shift, 3, "")
         "sw_shift_d: mov eax, -1\nret\n"
         TABLE "sw_shift_T:\n" ROW(sw_shift, 0) ROW(sw_shift, 1)
         ROW(sw_shift, 2) ROW(sw_shift, 3) CODE)

/* As sw_shift with a bound that is no multiple of 8 less one: values 0x1d
   to 0x1f leave to the default although their row is that of 0x18. */
FUNCTION(sw_shift_unaligned,
         "mov eax, " A1 "\n"
         "shr eax, 3\n"
         "cmp " A1 ", 0x1c\n"
         "ja sw_shift_unaligned_d\n"
         "lea r8, [rip + sw_shift_unaligned_T]\n"
         "movsxd rax, dword ptr [r8 + rax*4]\n"
         "add rax, r8\n"
         "jmp rax\n"
         CASE(sw_shift_unaligned, 0, "") CASE(sw_shift_unaligned, 1, "")
         CASE(sw_shift_unaligned, 2, "") CASE(sw_shift_unaligned, 3, "")
         "sw_shift_unaligned_d: mov eax, -1\nret\n"
         TABLE "sw_shift_unaligned_T:\n" ROW(sw_shift_unaligned, 0)
         ROW(sw_shift_unaligned, 1) ROW(sw_shift_unaligned, 2)
         ROW(sw_shift_unaligned, 3) CODE)

/* Unoptimised GCC: the row offset scaled into one register, the table in
   another, a 32-bit load and CDQE. Cases 3 to 7. */
FUNCTION(sw_o0,
         "mov eax, " A0 "\n"
         "sub eax, 3\n"
         "cmp eax, 4\n"
         "ja sw_o0_d\n"
         "mov eax, eax\n"
         "lea rdx, [rax*4]\n"
         "lea rax, [rip + sw_o0_T]\n"
         "mov eax, dword ptr [rdx + rax]\n"
         "cdqe\n"
         "lea rdx, [rip + sw_o0_T]\n"
         "add rax, rdx\n"
         "jmp rax\n"
         CASE(sw_o0, 0, "") CASE(sw_o0, 1, "") CASE(sw_o0, 2, "")
         CASE(sw_o0, 3, "") CASE(sw_o0, 4, "")
         "sw_o0_d: mov eax, -1\nret\n"
         TABLE "sw_o0_T:\n" ROW(sw_o0, 0) ROW(sw_o0, 1) ROW(sw_o0, 2)
         ROW(sw_o0, 3) ROW(sw_o0, 4) CODE)

/* A `jae` guard: the dispatch is reached for 0 to 4. */
FUNCTION(sw_below,
         "cmp " A0 ", 5\n"
         "jae sw_below_d\n"
         "mov eax, " A0 "\n"
         "lea r8, [rip + sw_below_T]\n"
         "movsxd rax, dword ptr [r8 + rax*4]\n"
         "add rax, r8\n"
         "jmp rax\n"
         CASE(sw_below, 0, "") CASE(sw_below, 1, "") CASE(sw_below, 2, "")
         CASE(sw_below, 3, "") CASE(sw_below, 4, "")
         "sw_below_d: mov eax, -1\nret\n"
         TABLE "sw_below_T:\n" ROW(sw_below, 0) ROW(sw_below, 1)
         ROW(sw_below, 2) ROW(sw_below, 3) ROW(sw_below, 4) CODE)

/* `switch (p->field)`: the guard compares memory, a copy of an unrelated
   register lies between it and its branch, and the reload overwrites the
   register that addressed it. */
FUNCTION(sw_memory,
         "mov rax, " A0Q "\n"
         "cmp dword ptr [rax + 8], 3\n"
         "mov r9, " A1Q "\n"
         "ja sw_memory_d\n"
         "mov eax, dword ptr [rax + 8]\n"
         "lea r8, [rip + sw_memory_T]\n"
         "movsxd rax, dword ptr [r8 + rax*4]\n"
         "add rax, r8\n"
         "jmp rax\n"
         CASE(sw_memory, 0, "") CASE(sw_memory, 1, "") CASE(sw_memory, 2, "")
         CASE(sw_memory, 3, "")
         "sw_memory_d: mov eax, -1\nret\n"
         TABLE "sw_memory_T:\n" ROW(sw_memory, 0) ROW(sw_memory, 1)
         ROW(sw_memory, 2) ROW(sw_memory, 3) CODE)

/* Shrink-wrapped: the prologue runs between the guard and the table load,
   and overwrites a register the base does not live in. */
FUNCTION(sw_wrapped,
         "cmp " A0 ", 3\n"
         "ja sw_wrapped_d\n"
         "lea r8, [rip + sw_wrapped_T]\n"
         "push rbp\n"
         "mov " A0 ", " A0 "\n"
         "mov rbp, rsp\n"
         "push rbx\n"
         "sub rsp, 0x28\n"
         "xor ebx, ebx\n"
         "movsxd rax, dword ptr [r8 + " A0Q "*4]\n"
         "add rax, r8\n"
         "jmp rax\n"
         CASE(sw_wrapped, 0, "add rsp, 0x28\npop rbx\npop rbp\n")
         CASE(sw_wrapped, 1, "add rsp, 0x28\npop rbx\npop rbp\n")
         CASE(sw_wrapped, 2, "add rsp, 0x28\npop rbx\npop rbp\n")
         CASE(sw_wrapped, 3, "add rsp, 0x28\npop rbx\npop rbp\n")
         "sw_wrapped_d: xor eax, eax\nret\n"
         TABLE "sw_wrapped_T:\n" ROW(sw_wrapped, 0) ROW(sw_wrapped, 1)
         ROW(sw_wrapped, 2) ROW(sw_wrapped, 3) CODE)

/* A flag write between the bounds check and its branch: the branch tests
   the second argument, not the bound. Not a table. */
FUNCTION(refuse_flags,
         "cmp " A0 ", 3\n"
         "test " A1 ", " A1 "\n"
         "ja refuse_flags_d\n"
         "mov eax, " A0 "\n"
         "lea r8, [rip + refuse_flags_T]\n"
         "movsxd rax, dword ptr [r8 + rax*4]\n"
         "add rax, r8\n"
         "jmp rax\n"
         CASE(refuse_flags, 0, "") CASE(refuse_flags, 1, "")
         CASE(refuse_flags, 2, "") CASE(refuse_flags, 3, "")
         "refuse_flags_d: mov eax, -1\nret\n"
         TABLE "refuse_flags_T:\n" ROW(refuse_flags, 0) ROW(refuse_flags, 1)
         ROW(refuse_flags, 2) ROW(refuse_flags, 3) CODE)

/* The compared register is overwritten before the branch: the index is
   not the value the guard bounded. Not a table. */
FUNCTION(refuse_overwrite,
         "cmp " A0 ", 3\n"
         "mov " A0 ", " A1 "\n"
         "ja refuse_overwrite_d\n"
         "mov eax, " A0 "\n"
         "lea r8, [rip + refuse_overwrite_T]\n"
         "movsxd rax, dword ptr [r8 + rax*4]\n"
         "add rax, r8\n"
         "jmp rax\n"
         CASE(refuse_overwrite, 0, "") CASE(refuse_overwrite, 1, "")
         CASE(refuse_overwrite, 2, "") CASE(refuse_overwrite, 3, "")
         "refuse_overwrite_d: mov eax, -1\nret\n"
         TABLE "refuse_overwrite_T:\n" ROW(refuse_overwrite, 0)
         ROW(refuse_overwrite, 1) ROW(refuse_overwrite, 2)
         ROW(refuse_overwrite, 3) CODE)

/* Speculative devirtualisation of `p->f()` in tail position: a direct
   tail jump to the expected method, an indirect one otherwise. Neither
   touches the stack. */
FUNCTION(devirt,
         "mov rax, qword ptr [" A0Q "]\n"
         "lea r8, [rip + known]\n"
         "mov rax, qword ptr [rax + 0x60]\n"
         "cmp rax, r8\n"
         "jne devirt_other\n"
         "jmp known\n"
         "devirt_other: jmp rax\n")

FUNCTION(known, "mov eax, 1\nret\n")

/* The guard compares the low half of a join of two zero-extended values
   shifted right; the dispatch indexes the table with the whole register.
   Each path into the guard leaves 0 out (`test eax, eax; je`), and row 0
   is the default. */
FUNCTION(sw_joined,
         "test " A1 ", " A1 "\n"
         "je sw_joined_b\n"
         "mov eax, " A0 "\n"
         "shr eax, 3\n"
         "test eax, eax\n"
         "je sw_joined_d\n"
         "jmp sw_joined_g\n"
         "sw_joined_b: mov eax, " A0 "\n"
         "shr eax, 4\n"
         "test eax, eax\n"
         "je sw_joined_d\n"
         "sw_joined_g: cmp eax, 4\n"
         "ja sw_joined_d\n"
         "lea r8, [rip + sw_joined_T]\n"
         "movsxd rax, dword ptr [r8 + rax*4]\n"
         "add rax, r8\n"
         "jmp rax\n"
         CASE(sw_joined, 1, "") CASE(sw_joined, 2, "") CASE(sw_joined, 3, "")
         CASE(sw_joined, 4, "")
         "sw_joined_d: mov eax, -1\nret\n"
         TABLE "sw_joined_T:\n.long sw_joined_d - sw_joined_T\n"
         ROW(sw_joined, 1) ROW(sw_joined, 2) ROW(sw_joined, 3)
         ROW(sw_joined, 4) CODE)

#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif

EXPORT int entry(int x, int y, void *p) {
    return sw_gap(x) + sw_shift(x, y) + sw_shift_unaligned(x, y) + sw_o0(x) +
           sw_below(x) + sw_memory(p, y) + sw_wrapped(x) + refuse_flags(x, y) +
           refuse_overwrite(x, y) + devirt(p) + known(p) + sw_joined(x, y);
}
