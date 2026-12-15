# ___chkstk_ms as compiler-rt's chkstk.S gives it (the same routine zig's
# compiler_rt links for x86_64-windows-gnu), written out here because
# probe.dll links no runtime library.
.text
.globl ___chkstk_ms
___chkstk_ms:
        push   %rcx
        push   %rax
        cmp    $0x1000,%rax
        lea    24(%rsp),%rcx
        jb     1f
2:
        sub    $0x1000,%rcx
        test   %rcx,(%rcx)
        sub    $0x1000,%rax
        cmp    $0x1000,%rax
        ja     2b
1:
        sub    %rax,%rcx
        test   %rcx,(%rcx)
        pop    %rax
        pop    %rcx
        ret
