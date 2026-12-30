; copy_blocks(to, from, bytes): `bytes` is at least 16. The last 64 bytes or
; fewer go through a table of 16-byte copies that fall into each other. Its
; block has three ways in, each behind a comparison of r8: twice `jbe` with
; 64, and the end of the loop, where r8 is below 64. So the index is 0 to 4.

EXTERN __ImageBase:BYTE

_RDATA SEGMENT READONLY ALIGN(16) 'CONST'
steps   DD IMAGEREL copy0, IMAGEREL copy16, IMAGEREL copy32
        DD IMAGEREL copy48, IMAGEREL copy64
_RDATA ENDS

.code

PUBLIC copy_blocks
copy_blocks PROC
        mov     rax, rcx
        lea     r10, __ImageBase
        movdqu  xmm0, XMMWORD PTR [rdx]
        movdqu  xmm5, XMMWORD PTR [rdx+r8-16]
        cmp     r8, 64
        jbe     tail
        mov     r9, rcx
        and     r9, 15
        sub     r9, 16
        sub     rcx, r9
        sub     rdx, r9
        add     r8, r9
        cmp     r8, 64
        jbe     tail
again:
        movdqu  xmm1, XMMWORD PTR [rdx]
        movdqu  xmm2, XMMWORD PTR [rdx+16]
        movdqu  xmm3, XMMWORD PTR [rdx+32]
        movdqu  xmm4, XMMWORD PTR [rdx+48]
        movdqa  XMMWORD PTR [rcx], xmm1
        movdqa  XMMWORD PTR [rcx+16], xmm2
        movdqa  XMMWORD PTR [rcx+32], xmm3
        movdqa  XMMWORD PTR [rcx+48], xmm4
        add     rcx, 64
        add     rdx, 64
        sub     r8, 64
        cmp     r8, 64
        jae     again
tail:
        lea     r9, [r8+15]
        and     r9, -16
        mov     r11, r9
        shr     r11, 4
        mov     r11d, DWORD PTR [r10+r11*4+IMAGEREL steps]
        add     r11, r10
        jmp     r11
copy64::
        movdqu  xmm1, XMMWORD PTR [rdx+r9-64]
        movdqu  XMMWORD PTR [rcx+r9-64], xmm1
copy48::
        movdqu  xmm1, XMMWORD PTR [rdx+r9-48]
        movdqu  XMMWORD PTR [rcx+r9-48], xmm1
copy32::
        movdqu  xmm1, XMMWORD PTR [rdx+r9-32]
        movdqu  XMMWORD PTR [rcx+r9-32], xmm1
copy16::
        movdqu  XMMWORD PTR [rcx+r8-16], xmm5
copy0::
        movdqu  XMMWORD PTR [rax], xmm0
        ret
copy_blocks ENDP

; Has the image's only unwind row, so the others are known to have none.
PUBLIC framed
framed PROC FRAME
        push    rbx
        .pushreg rbx
        .endprolog
        mov     rbx, rcx
        lea     rax, [rbx+rbx*2]
        pop     rbx
        ret
framed ENDP

; The same table where the third way in says nothing about r8: `loose`
; jumps to the block with the value the caller gave.
PUBLIC copy_loose
copy_loose PROC
        mov     rax, rcx
        lea     r10, __ImageBase
        movdqu  xmm0, XMMWORD PTR [rdx]
        movdqu  xmm5, XMMWORD PTR [rdx+r8-16]
        cmp     r8, 64
        jbe     tail
        test    r9d, r9d
        jne     tail
        ret
tail:
        lea     r9, [r8+15]
        and     r9, -16
        mov     r11, r9
        shr     r11, 4
        mov     r11d, DWORD PTR [r10+r11*4+IMAGEREL loose]
        add     r11, r10
        jmp     r11
loose16::
        movdqu  XMMWORD PTR [rcx+r8-16], xmm5
loose0::
        movdqu  XMMWORD PTR [rax], xmm0
        ret
copy_loose ENDP

_RDATA SEGMENT READONLY ALIGN(16) 'CONST'
        ALIGN   16
loose   DD IMAGEREL loose0, IMAGEREL loose16, IMAGEREL loose16
        DD IMAGEREL loose16, IMAGEREL loose16
_RDATA ENDS

END
