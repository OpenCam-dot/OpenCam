.text
# 둥근 모서리의 바깥에서 안으로 여덟 칸씩 이동한다. RGB는 그대로 두고 알파만 바꾼다.
.p2align 5
.Lcorner_x:
    .long 0, 1, 2, 3, 4, 5, 6, 7
.Lcorner_flip:
    .long 7, 6, 5, 4, 3, 2, 1, 0
.macro oc_corner row
    vmovdqu ymm1, [\row]
    vpsrld ymm2, ymm1, 24
    vcvtdq2ps ymm2, ymm2
    vmulps ymm2, ymm2, ymm0
    vcvttps2dq ymm2, ymm2
    vpslld ymm2, ymm2, 24
    vpblendvb ymm1, ymm1, ymm2, ymm5
    vmovdqu [\row], ymm1
.endm
.globl oc_corners
oc_corners:
    lea r10, [rcx + r8 - 32]
    lea r11, [rdx + r8 - 32]
    xor eax, eax
    vbroadcastss ymm4, [r9 + 12]
    vpcmpeqd ymm5, ymm5, ymm5
    vpslld ymm5, ymm5, 24
.Lcorner_next:
    vmovd xmm0, eax
    vpbroadcastd ymm0, xmm0
    vpaddd ymm0, ymm0, [rip + .Lcorner_x]
    vcvtdq2ps ymm0, ymm0
    vbroadcastss ymm1, [r9 + 8]
    vbroadcastss ymm2, [r9]
    vbroadcastss ymm3, [r9 + 4]
    vaddps ymm0, ymm0, ymm1
    vsubps ymm0, ymm0, ymm2
    vmulps ymm0, ymm0, ymm0
    vaddps ymm0, ymm0, ymm3
    vsqrtps ymm0, ymm0
    vsubps ymm0, ymm2, ymm0
    vaddps ymm0, ymm0, ymm1
    vpxor ymm1, ymm1, ymm1
    vmaxps ymm0, ymm0, ymm1
    vminps ymm0, ymm0, ymm4
    vcmpps ymm1, ymm0, ymm4, 0
    vmovmskps r8d, ymm1
    cmp r8d, 255
    je .Lcorner_done
    oc_corner rcx
    oc_corner rdx
    vmovdqa ymm3, [rip + .Lcorner_flip]
    vpermps ymm0, ymm3, ymm0
    oc_corner r10
    oc_corner r11
    add rcx, 32
    add rdx, 32
    sub r10, 32
    sub r11, 32
    add rax, 8
    cmp rax, [rsp + 40]
    jb .Lcorner_next
.Lcorner_done:
    vzeroupper
    ret
.purgem oc_corner

# 셀이 작은 경우를 위해 4칸짜리 끝부분도 한 번에 쓴다.
.p2align 4
.globl oc_glyph
oc_glyph:
    vmovd xmm2, r9d
    vpbroadcastd ymm2, xmm2
    vpcmpeqd ymm3, ymm3, ymm3
    vpslld ymm3, ymm3, 24
.Lglyph:
    cmp r8, 8
    jb .Lglyph_end
    vpmovsxbd ymm0, qword ptr [rdx]
    vpsrad ymm0, ymm0, 31
    vpand ymm0, ymm0, ymm2
    vpand ymm1, ymm3, [rcx]
    vpor ymm0, ymm0, ymm1
    vmovdqu [rcx], ymm0
    add rdx, 8
    add rcx, 32
    sub r8, 8
    jne .Lglyph
    jmp .Lglyph_done
.Lglyph_end:
    vpmovsxbd xmm0, dword ptr [rdx]
    vpsrad xmm0, xmm0, 31
    vpand xmm0, xmm0, xmm2
    vpand xmm1, xmm3, [rcx]
    vpor xmm0, xmm0, xmm1
    vmovdqu [rcx], xmm0
.Lglyph_done:
    vzeroupper
    ret
.p2align 5
.Lcolor_rgb:
    .fill 8, 4, 0x00ffffff
.Lcolor_byte:
    .fill 8, 4, 255
.Lcolor_alpha:
    .fill 8, 4, 0xff000000
.Lcolor_half:
    .fill 8, 4, 0x3f000000
.Lcolor_red:
    .fill 8, 4, 0x3e991687
.Lcolor_green:
    .fill 8, 4, 0x3f1645a2
.Lcolor_blue:
    .fill 8, 4, 0x3de978d5
.Lcolor_gray:
    .fill 8, 4, 0x00010101

# RCX부터 RDX바이트까지 알파를 제외한 채널만 반전한다.
.p2align 4
.globl oc_invert
oc_invert:
    vmovdqa ymm0, [rip + .Lcolor_rgb]
.Linvert:
    vpxor ymm1, ymm0, [rcx]
    vmovdqu [rcx], ymm1
    add rcx, 32
    sub rdx, 32
    jnz .Linvert
    vzeroupper
    ret

# 한 색으로 채운다. R8D의 하위 바이트부터 빨강, 초록, 파랑, 알파다.
.p2align 4
.globl oc_fill
oc_fill:
    vmovd xmm0, r8d
    vpbroadcastd ymm0, xmm0
.Lfill:
    vmovdqu [rcx], ymm0
    add rcx, 32
    sub rdx, 32
    jnz .Lfill
    vzeroupper
    ret

# 채널별로 미리 계산해 둔 표(256개씩 세 벌)를 찾는다.
# 인덱스가 항상 0~255이므로 각 1024바이트 표를 벗어나지 않는다.
.p2align 4
.globl oc_color_table
oc_color_table:
    vmovdqa ymm5, [rip + .Lcolor_byte]
.Ltable:
    # 여덟 픽셀의 같은 채널을 한 번에 찾는다. 읽을 때마다 마스크가 지워져 다시 채운다.
    vmovdqu ymm0, [rcx]
    vpand ymm1, ymm0, ymm5
    vpcmpeqd ymm2, ymm2, ymm2
    vpgatherdd ymm3, [r8 + ymm1*4], ymm2
    vpsrld ymm1, ymm0, 8
    vpand ymm1, ymm1, ymm5
    vpcmpeqd ymm2, ymm2, ymm2
    vpgatherdd ymm4, [r8 + ymm1*4 + 1024], ymm2
    vpor ymm3, ymm3, ymm4
    vpsrld ymm1, ymm0, 16
    vpand ymm1, ymm1, ymm5
    vpcmpeqd ymm2, ymm2, ymm2
    vpgatherdd ymm4, [r8 + ymm1*4 + 2048], ymm2
    vpand ymm0, ymm0, [rip + .Lcolor_alpha]
    vpor ymm0, ymm0, ymm4
    vpor ymm0, ymm0, ymm3
    vmovdqu [rcx], ymm0
    add rcx, 32
    sub rdx, 32
    jnz .Ltable
    vzeroupper
    ret

# 위·가운데·아래 세 줄의 밝기로 여덟 칸씩 소벨 윤곽선을 구한다.
# 임계값에 가까운 색도 원본과 같도록 덧셈·뺄셈 순서와 제곱근을 유지한다.
.p2align 4
.globl oc_outline
oc_outline:
    mov rax, [rsp + 40]
    vbroadcastss ymm5, dword ptr [rsp + 48]
.Loutline:
    # 오른쪽 세 칸의 합에서 왼쪽 세 칸을 뺀다.
    vmovups ymm0, [rcx + 8]
    vmovups ymm1, [rdx + 8]
    vaddps ymm1, ymm1, ymm1
    vaddps ymm0, ymm0, ymm1
    vaddps ymm0, ymm0, [r8 + 8]
    vsubps ymm0, ymm0, [rcx]
    vmovups ymm1, [rdx]
    vaddps ymm1, ymm1, ymm1
    vsubps ymm0, ymm0, ymm1
    vsubps ymm0, ymm0, [r8]
    # 아래 세 칸의 합에서 위 세 칸을 뺀다.
    vmovups ymm1, [r8]
    vmovups ymm2, [r8 + 4]
    vaddps ymm2, ymm2, ymm2
    vaddps ymm1, ymm1, ymm2
    vaddps ymm1, ymm1, [r8 + 8]
    vsubps ymm1, ymm1, [rcx]
    vmovups ymm2, [rcx + 4]
    vaddps ymm2, ymm2, ymm2
    vsubps ymm1, ymm1, ymm2
    vsubps ymm1, ymm1, [rcx + 8]
    vmulps ymm0, ymm0, ymm0
    vmulps ymm1, ymm1, ymm1
    vaddps ymm0, ymm0, ymm1
    vsqrtps ymm0, ymm0
    vcmpps ymm0, ymm0, ymm5, 30
    vpsrld ymm0, ymm0, 8
    vpandn ymm0, ymm0, [r9 + 4]
    vmovdqu [r9 + 4], ymm0
    add rcx, 32
    add rdx, 32
    add r8, 32
    add r9, 32
    sub rax, 32
    jnz .Loutline
    vzeroupper
    ret

# 밝기는 Rust와 같은 순서로 0.299 R + 0.587 G + 0.114 B를 계산한다.
# R9D로 결과 형식을 고른다. 0은 흑백, 1은 판화, 2는 실수 배열이다.
.p2align 4
.globl oc_gray
oc_gray:
    xor r9d, r9d
    jmp .Lluma
.p2align 4
.globl oc_print
oc_print:
    vbroadcastss ymm5, xmm2
    mov r9d, 1
    jmp .Lluma
.p2align 4
.globl oc_luma
oc_luma:
    mov r9d, 2
.Lluma:
    vmovdqu ymm0, [rcx]
    vpand ymm1, ymm0, [rip + .Lcolor_byte]
    vpsrld ymm2, ymm0, 8
    vpand ymm2, ymm2, [rip + .Lcolor_byte]
    vpsrld ymm3, ymm0, 16
    vpand ymm3, ymm3, [rip + .Lcolor_byte]
    vcvtdq2ps ymm1, ymm1
    vcvtdq2ps ymm2, ymm2
    vcvtdq2ps ymm3, ymm3
    vmulps ymm1, ymm1, [rip + .Lcolor_red]
    vmulps ymm2, ymm2, [rip + .Lcolor_green]
    vmulps ymm3, ymm3, [rip + .Lcolor_blue]
    vaddps ymm1, ymm1, ymm2
    vaddps ymm1, ymm1, ymm3
    cmp r9d, 2
    je .Lwrite_luma
    test r9d, r9d
    jnz .Lthreshold
    # 0.5를 먼저 더하면 바로 아래 실수도 1로 반올림될 수 있어 소수부를 따로 비교한다.
    vcvttps2dq ymm2, ymm1
    vcvtdq2ps ymm3, ymm2
    vsubps ymm1, ymm1, ymm3
    vcmpps ymm1, ymm1, [rip + .Lcolor_half], 13
    vpsubd ymm1, ymm2, ymm1
    vpmulld ymm1, ymm1, [rip + .Lcolor_gray]
    jmp .Lwrite_gray
.Lthreshold:
    vcmpps ymm1, ymm1, ymm5, 30
.Lwrite_gray:
    vpand ymm1, ymm1, [rip + .Lcolor_rgb]
    vpsrld ymm0, ymm0, 24
    vpslld ymm0, ymm0, 24
    vpor ymm1, ymm1, ymm0
    vmovdqu [rcx], ymm1
    jmp .Lnext_luma
.Lwrite_luma:
    vmovups [r8], ymm1
    add r8, 32
.Lnext_luma:
    add rcx, 32
    sub rdx, 32
    jnz .Lluma
    vzeroupper
    ret
