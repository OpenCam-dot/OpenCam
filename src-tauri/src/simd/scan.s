.text
.p2align 5
.Lscan_rgb:
    .fill 8, 4, 0x00ffffff
.Lscan_one:
    .fill 8, 4, 1

# 한 번에 두 픽셀의 빨강, 초록, 파랑과 가중치를 합친다.
# 65536픽셀씩 끊으므로 255 × 255씩 더해도 한 채널의 합이 32비트를 넘지 않는다.
.macro oc_total name, weight
.p2align 4
.globl oc_\name
oc_\name:
    vmovdqa ymm4, [rip + .Lscan_one]
    vpxor ymm2, ymm2, ymm2
.Lsum_\name:
    vpmovzxbd ymm0, qword ptr [rcx]
.if \weight != 0
    vpshufd ymm1, ymm0, 255
.endif
    vpblendd ymm0, ymm0, ymm4, 0x88
.if \weight == 1
    vpminud ymm1, ymm1, ymm4
.endif
.if \weight != 0
    vpmulld ymm0, ymm0, ymm1
.endif
    vpaddd ymm2, ymm2, ymm0
    add rcx, 8
    sub rdx, 8
    jnz .Lsum_\name
    vextracti128 xmm3, ymm2, 1
    vpaddd xmm2, xmm2, xmm3
    vmovdqu [r8], xmm2
    vzeroupper
    ret
.endm
oc_total sum_all, 0
oc_total sum_visible, 1
oc_total sum_alpha, 2
.purgem oc_total

# 경계와 연결된 곳만 고르는 옵션이 꺼져 있으면 여덟 픽셀씩 거리를 비교한다.
# 제곱의 합은 정수로 정확하게 구하고, 마지막 제곱근과 비교는 f32로 한다.
.p2align 4
.globl oc_chroma
oc_chroma:
    vbroadcastss ymm3, xmm3
    vmovd xmm4, r8d
    vpbroadcastd ymm4, xmm4
    vpbroadcastd ymm5, dword ptr [rsp + 40]
.Lchroma:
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
    vptest ymm5, ymm5
    jz .Lchroma_remove
    vpblendvb ymm0, ymm0, ymm5, ymm1
    jmp .Lchroma_write
.Lchroma_remove:
    vpslld ymm1, ymm1, 24
    vpandn ymm0, ymm1, ymm0
.Lchroma_write:
    vmovdqu [rcx], ymm0
    add rcx, 32
    sub rdx, 32
    jnz .Lchroma
    vzeroupper
    ret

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
