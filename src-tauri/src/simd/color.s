.text
.p2align 5
.Lcolor_rgb:
    .fill 8, 4, 0x00ffffff
.Lcolor_byte:
    .fill 8, 4, 255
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
    # 표 세 개가 작으므로 채널 위치에 맞춰 둔 32비트 값을 각각 바로 읽는다.
.Ltable:
    .irp offset, 0,4,8,12,16,20,24,28
        movzx eax, byte ptr [rcx + \offset]
        movzx r9d, byte ptr [rcx + \offset + 1]
        movzx r10d, byte ptr [rcx + \offset + 2]
        mov r11d, dword ptr [rcx + \offset]
        mov eax, [r8 + rax*4]
        mov r9d, [r8 + r9*4 + 1024]
        mov r10d, [r8 + r10*4 + 2048]
        and r11d, 0xff000000
        or eax, r9d
        or r10d, r11d
        or eax, r10d
        mov [rcx + \offset], eax
    .endr
    add rcx, 32
    sub rdx, 32
    jnz .Ltable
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
