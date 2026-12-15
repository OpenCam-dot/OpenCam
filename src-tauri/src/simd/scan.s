.text
.p2align 5
.Lscan_rgb:
    .fill 8, 4, 0x00ffffff
.Lscan_one:
    .fill 8, 4, 1

# 한 번에 두 픽셀의 빨강, 초록, 파랑과 가중치를 합친다.
# 65536픽셀씩 끊으므로 255 × 255씩 더해도 한 채널의 합이 32비트를 넘지 않는다.
.macro oc_add_pixels weight, single
.if \single
    vpmovzxbd xmm0, dword ptr [rcx]
.else
    vpmovzxbd ymm0, qword ptr [rcx]
.endif
.if \weight != 0
    vpshufd ymm1, ymm0, 255
.endif
.if \single
    vpblendd ymm0, ymm0, ymm4, 0x08
.else
    vpblendd ymm0, ymm0, ymm4, 0x88
.endif
.if \weight == 1
    vpminud ymm1, ymm1, ymm4
.endif
.if \weight != 0
    vpmulld ymm0, ymm0, ymm1
.endif
    vpaddd ymm2, ymm2, ymm0
.endm
.macro oc_total name, weight, cell
.p2align 4
.globl oc_\name
oc_\name:
    vmovdqa ymm4, [rip + .Lscan_one]
    vpxor ymm2, ymm2, ymm2
.if \cell
    mov r11, [rsp + 40]
    sub r11, rdx
.Lrow_\name:
    mov r10, rdx
    cmp r10, 8
    jb .Llast_\name
.endif
.Lsum_\name:
    oc_add_pixels \weight, 0
    add rcx, 8
.if \cell
    sub r10, 8
    cmp r10, 8
    jae .Lsum_\name
    test r10, r10
    jz .Lnext_row_\name
.Llast_\name:
    oc_add_pixels \weight, 1
    add rcx, 4
.Lnext_row_\name:
    add rcx, r11
    dec r9
    jnz .Lrow_\name
.else
    sub rdx, 8
    jnz .Lsum_\name
.endif
    vextracti128 xmm3, ymm2, 1
    vpaddd xmm2, xmm2, xmm3
    vmovdqu [r8], xmm2
    vzeroupper
    ret
.endm
oc_total sum_all, 0, 0
oc_total sum_visible, 1, 0
oc_total sum_alpha, 2, 0
oc_total cell_all, 0, 1
oc_total cell_alpha, 2, 1
.purgem oc_total
.purgem oc_add_pixels

# 일반 크로마키는 픽셀을 바로 바꾸고, 인접 영역은 같은 판정 결과를 한 칸에 1바이트씩 남긴다.
# 제곱의 합은 정수로 정확하게 구하고, 마지막 제곱근과 비교는 f32로 한다.
.macro oc_key name, mask
.p2align 4
.globl \name
\name:
    vbroadcastss ymm3, xmm3
    vmovd xmm4, r8d
    vpbroadcastd ymm4, xmm4
.if \mask
    mov r10, [rsp + 40]
.else
    vpbroadcastd ymm5, dword ptr [rsp + 40]
.endif
.Lnext_\name:
    vmovdqu ymm0, [rcx]
    vpand ymm1, ymm0, [rip + .Lscan_rgb]
    vpsubusb ymm2, ymm4, ymm1
    vpsubusb ymm1, ymm1, ymm4
    vpor ymm1, ymm1, ymm2
    vextracti128 xmm2, ymm1, 1
    vpmovzxbw ymm1, xmm1
    vpmovzxbw ymm2, xmm2
    vpmaddwd ymm1, ymm1, ymm1
    vpmaddwd ymm2, ymm2, ymm2
    vphaddd ymm1, ymm1, ymm2
    vpermq ymm1, ymm1, 0xd8
    vcvtdq2ps ymm1, ymm1
    vsqrtps ymm1, ymm1
    vcmpps ymm1, ymm1, ymm3, 18
.if \mask
    vextracti128 xmm2, ymm1, 1
    vpackssdw xmm1, xmm1, xmm2
    vpacksswb xmm1, xmm1, xmm1
    vmovq [r10], xmm1
    add r10, 8
.else
    vptest ymm5, ymm5
    jz .Lchroma_remove
    vpblendvb ymm0, ymm0, ymm5, ymm1
    jmp .Lchroma_write
.Lchroma_remove:
    vpslld ymm1, ymm1, 24
    vpandn ymm0, ymm1, ymm0
.Lchroma_write:
    vmovdqu [rcx], ymm0
.endif
    add rcx, 32
    sub rdx, 32
    jnz .Lnext_\name
    vzeroupper
    ret
.endm

oc_key oc_chroma, 0
oc_key oc_key_mask, 1
.purgem oc_key

# HDR 각 채널의 16비트를 표의 인덱스로 쓴다. 알파는 항상 불투명이다.
.macro hdr_line name, step
.p2align 4
.globl \name
\name:
    .irp offset, 0, 8, 16, 24
        movzx eax, word ptr [rcx + \offset]
        movzx r10d, word ptr [rcx + \offset + 2]
        movzx r11d, word ptr [rcx + \offset + 4]
        movzx eax, byte ptr [r9 + rax]
        movzx r10d, byte ptr [r9 + r10]
        movzx r11d, byte ptr [r9 + r11]
        shl r10d, 8
        shl r11d, 16
        or eax, r10d
        or r11d, 0xff000000
        or eax, r11d
    .if \step < 0
        mov [rdx - 4 - \offset/2], eax
    .else
        mov [rdx + \offset/2], eax
    .endif
    .endr
    add rcx, 32
    add rdx, \step
    sub r8, 32
    jnz \name
    ret
.endm

hdr_line oc_hdr, 16
hdr_line oc_reverse_hdr, -16

# 지우개 안쪽으로 위나 아래 한 줄의 색을 번지게 한다. 3 × 255까지는 21846을 곱한 상위 16비트가 몫이다.
.p2align 4
.globl oc_spread
oc_spread:
    mov eax, 21846
    vmovd xmm4, eax
    vpbroadcastw ymm4, xmm4
.Lspread:
    vpmovzxbw ymm0, [rcx]
    vpmovzxbw ymm1, [rcx + 4]
    vpmovzxbw ymm2, [rcx + 8]
    vpaddw ymm0, ymm0, ymm1
    vpaddw ymm0, ymm0, ymm2
    vpmulhuw ymm0, ymm0, ymm4
    vextracti128 xmm1, ymm0, 1
    vpackuswb xmm0, xmm0, xmm1
    vmovdqu [rdx], xmm0
    add rcx, 16
    add rdx, 16
    sub r8, 16
    jnz .Lspread
    vzeroupper
    ret

# 지우개 마무리. 9 × 255 이하의 합은 7282를 곱한 상위 16비트가 9로 나눈 몫과 같다.
.p2align 4
.globl oc_smooth
oc_smooth:
    mov r10, [rsp + 40]
    mov eax, 7282
    vmovd xmm4, eax
    vpbroadcastw ymm4, xmm4
    vpcmpeqd xmm5, xmm5, xmm5
    vpslld xmm5, xmm5, 24
.Lsmooth:
    vpxor ymm0, ymm0, ymm0
    .irp reg, rcx, rdx, r8
        .irp offset, 0, 4, 8
            vpmovzxbw ymm1, [\reg + \offset]
            vpaddw ymm0, ymm0, ymm1
        .endr
        add \reg, 16
    .endr
    vpmulhuw ymm0, ymm0, ymm4
    vextracti128 xmm1, ymm0, 1
    vpackuswb xmm0, xmm0, xmm1
    vpblendvb xmm0, xmm0, [r9], xmm5
    vmovdqu [r9], xmm0
    add r9, 16
    sub r10, 16
    jnz .Lsmooth
    vzeroupper
    ret
