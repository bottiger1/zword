/* Review probes (asm): e2 hands the address of the slot it pushed RSI to
   on to g_ptr2, which reads RSI through it; k_13 reads RDI and RDX, k_2
   only RSI. Each c_* caller sets RDI and leaves RSI and RDX untouched. */
.intel_syntax noprefix
.text
.globl g_ptr2
.type g_ptr2, @function
g_ptr2:
 mov rax, [rdi]
 ret
.size g_ptr2, .-g_ptr2
.globl e2
.type e2, @function
e2:
 push rbx
 mov rbx, [rdi]
 push rsi
 mov rdi, rsp
 call g_ptr2
 pop rsi
 add rax, rbx
 pop rbx
 ret
.size e2, .-e2
.globl c_e2
.type c_e2, @function
c_e2:
 add rdi, 1
 call e2
 add rax, 1
 ret
.size c_e2, .-c_e2
.intel_syntax noprefix
.text
.globl k_123
.type k_123, @function
k_123:
 lea rax, [rdi + rsi]
 add rax, rdx
 ret
.size k_123, .-k_123
.globl c_k_123
.type c_k_123, @function
c_k_123:
 add rdi, 1
 call k_123
 add rax, 1
 ret
.size c_k_123, .-c_k_123
.globl k_13
.type k_13, @function
k_13:
 lea rax, [rdi + rdx]
 ret
.size k_13, .-k_13
.globl c_k_13
.type c_k_13, @function
c_k_13:
 add rdi, 1
 call k_13
 add rax, 1
 ret
.size c_k_13, .-c_k_13
.globl k_2
.type k_2, @function
k_2:
 lea rax, [rsi + 1]
 ret
.size k_2, .-k_2
.globl c_k_2
.type c_k_2, @function
c_k_2:
 add rdi, 1
 call k_2
 add rax, 1
 ret
.size c_k_2, .-c_k_2
