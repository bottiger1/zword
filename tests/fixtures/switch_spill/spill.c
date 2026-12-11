/* Guarded dispatches that spill a register in the dispatch block (System V,
 * hand-written; see README.md). Each case returns y + a distinct constant. */
#define CASES(p) \
    p "_c0: lea eax, [rsi + 100]\n ret\n" p "_c1: lea eax, [rsi + 101]\n ret\n" \
    p "_c2: lea eax, [rsi + 102]\n ret\n" p "_c3: lea eax, [rsi + 103]\n ret\n" \
    p "_c4: lea eax, [rsi + 104]\n ret\n" p "_c5: lea eax, [rsi + 105]\n ret\n" \
    p "_c6: lea eax, [rsi + 106]\n ret\n" p "_def: lea eax, [rsi + 999]\n ret\n"
#define ROW(p, i) ".long " p "_c" #i " - " p "_t\n"
#define TABLE(p) ".section .rodata\n.p2align 2\n" p "_t:\n" ROW(p,0) ROW(p,1) ROW(p,2) ROW(p,3) \
    ROW(p,4) ROW(p,5) ROW(p,6) ".text\n"
#define FN(name, body) ".globl " name "\n.type " name ", @function\n.p2align 4\n" name ":\n" body \
    CASES(name) ".size " name ", . - " name "\n" TABLE(name)

int spill_index(unsigned long x, int y);
int spill_base(unsigned long x, int y);
int spill_index32(unsigned long x, int y);

__asm__(".intel_syntax noprefix\n.text\n"
    /* The zero-extended index is stored before the table read. */
    FN("spill_index", "cmp edi, 6\n ja spill_index_def\n mov eax, edi\n mov qword ptr [rsp - 8], rax\n"
        " lea rdx, [rip + spill_index_t]\n movsxd rcx, dword ptr [rdx + rax*4]\n add rcx, rdx\n jmp rcx\n")
    /* The table base is stored before the table read. */
    FN("spill_base", "cmp edi, 6\n ja spill_base_def\n mov eax, edi\n lea rdx, [rip + spill_base_t]\n"
        " mov qword ptr [rsp - 8], rdx\n movsxd rcx, dword ptr [rdx + rax*4]\n add rcx, rdx\n jmp rcx\n")
    /* A 32-bit store of the index. */
    FN("spill_index32", "cmp edi, 6\n ja spill_index32_def\n mov eax, edi\n mov dword ptr [rsp - 8], eax\n"
        " lea rdx, [rip + spill_index32_t]\n movsxd rcx, dword ptr [rdx + rax*4]\n add rcx, rdx\n jmp rcx\n")
    ".att_syntax\n");

int spill_all(unsigned long x, int y) {
    return spill_index(x, y) + spill_base(x, y) + spill_index32(x, y);
}
