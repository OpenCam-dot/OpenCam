# 알파를 계산할 때는 4픽셀의 RGBA를 각각 16비트로 늘려 한꺼번에 처리한다.
# 0 <= x <= 65025에서 x / 255의 몫은 (x + 1) * 257의 상위 16비트다.
.text
.p2align 5
.Lalpha_255:
    .fill 8, 4, 0xff000000
.Lalpha_words:
    .quad 0x00ff000000000000, 0x00ff000000000000, 0x00ff000000000000, 0x00ff000000000000
.Lalpha_div:
    .fill 16, 2, 257
.Lalpha_round:
    .fill 16, 2, 128
.Lalpha_add:
    .fill 16, 2, 1
.Lalpha_strip:
    .byte 0,1,2,4,5,6,8,9,10,12,13,14,128,128,128,128

# RCX의 32바이트 묶음 중 알파가 255가 아닌 픽셀이 하나라도 있는지 확인한다.
.p2align 4
.globl oc_has_alpha
oc_has_alpha:
    vmovdqa ymm1, [rip + .Lalpha_255]
    mov eax, 1
.Lalpha_check:
    vmovdqu ymm0, [rcx]
    vptest ymm0, ymm1
    jnc .Lalpha_end
    add rcx, 32
    sub rdx, 32
    jnz .Lalpha_check
    xor eax, eax
.Lalpha_end:
    vzeroupper
    ret

# 흐리기 전 색상에 불투명도를 곱한다. 127을 더해 반올림하며 알파 자체는 그대로 둔다.
.p2align 4
.globl oc_premultiply
oc_premultiply:
    vmovdqa ymm2, [rip + .Lalpha_words]
    vmovdqa ymm3, [rip + .Lalpha_round]
    vmovdqa ymm4, [rip + .Lalpha_div]
.Lpremul:
    vpmovzxbw ymm0, xmmword ptr [rcx]
    vpshuflw ymm1, ymm0, 255
    vpshufhw ymm1, ymm1, 255
    vpor ymm0, ymm0, ymm2
    vpmullw ymm0, ymm0, ymm1
    vpaddw ymm0, ymm0, ymm3
    vpmulhuw ymm0, ymm0, ymm4
    vextracti128 xmm1, ymm0, 1
    vpackuswb xmm0, xmm0, xmm1
    vmovdqu [rcx], xmm0
    add rcx, 16
    sub rdx, 16
    jnz .Lpremul
    vzeroupper
    ret

# RCX는 앞 그림, RDX는 바탕 겸 출력. R8은 두 줄의 길이(16의 배수).
# 알파에 대해서는 앞 그림의 색을 255로 두어 a + 바탕 알파 * (255 - a) / 255를 얻는다.
.p2align 4
.globl oc_over
oc_over:
    vmovdqa ymm4, [rip + .Lalpha_words]
    vmovdqa ymm5, [rip + .Lalpha_div]
.Lover:
    vpmovzxbw ymm0, xmmword ptr [rcx]
    vpshuflw ymm1, ymm0, 255
    vpshufhw ymm1, ymm1, 255
    vpor ymm0, ymm0, ymm4
    vpmovzxbw ymm2, xmmword ptr [rdx]
    vpsubw ymm0, ymm0, ymm2
    vpmullw ymm0, ymm0, ymm1
    vpsllw ymm3, ymm2, 8
    vpsubw ymm3, ymm3, ymm2
    vpaddw ymm0, ymm0, ymm3
    vpaddw ymm0, ymm0, [rip + .Lalpha_add]
    vpmulhuw ymm0, ymm0, ymm5
    vextracti128 xmm1, ymm0, 1
    vpackuswb xmm0, xmm0, xmm1
    vmovdqu [rdx], xmm0
    add rcx, 16
    add rdx, 16
    sub r8, 16
    jnz .Lover
    vzeroupper
    ret

# MP4는 같은 버퍼에 RGBA를 쓴다. JPEG·BMP는 알파를 빼고 별도 버퍼에 12바이트만 쓴다.
.p2align 4
.globl oc_flatten
oc_flatten:
    xor r10d, r10d
    jmp .Lflatten_setup
.p2align 4
.globl oc_rgb
oc_rgb:
    mov r10d, 1
.Lflatten_setup:
    vmovd xmm2, r9d
    vpbroadcastd xmm2, xmm2
    vpmovzxbw ymm2, xmm2
    vpsllw ymm3, ymm2, 8
    vpsubw ymm3, ymm3, ymm2
    vpaddw ymm3, ymm3, [rip + .Lalpha_add]
    vmovdqa ymm4, [rip + .Lalpha_div]
    vmovdqa xmm5, [rip + .Lalpha_255]
.Lflatten:
    vmovdqu xmm0, [rcx]
    vptest xmm0, xmm5
    jc .Lopaque
    vpmovzxbw ymm0, xmm0
    vpshuflw ymm1, ymm0, 255
    vpshufhw ymm1, ymm1, 255
    vpor ymm0, ymm0, [rip + .Lalpha_words]
    vpsubw ymm0, ymm0, ymm2
    vpmullw ymm0, ymm0, ymm1
    vpaddw ymm0, ymm0, ymm3
    vpmulhuw ymm0, ymm0, ymm4
    vextracti128 xmm1, ymm0, 1
    vpackuswb xmm0, xmm0, xmm1
    test r10d, r10d
    jnz .Lrgb
    vmovdqu [rdx], xmm0
    jmp .Lnext_rgba
.Lopaque:
    test r10d, r10d
    jnz .Lrgb
.Lnext_rgba:
    add rdx, 16
    jmp .Lnext_pixel
.Lrgb:
    vpshufb xmm0, xmm0, [rip + .Lalpha_strip]
    vmovq [rdx], xmm0
    vpextrd dword ptr [rdx + 8], xmm0, 2
    add rdx, 12
.Lnext_pixel:
    add rcx, 16
    sub r8, 16
    jnz .Lflatten
    vzeroupper
    ret

# 알파를 곱했던 색을 되돌린다. 알파가 0이면 입력을 그대로 쓰고 0으로 나누지 않는다.
# 255 이하의 몫은 정수가 아니면 가장 가까운 정수와 적어도 1/255 차이다. 실수 나눗셈 뒤 버려도 같다.
.p2align 5
.Lalpha_one32:
    .fill 8, 4, 1
.p2align 4
.globl oc_unpremultiply
oc_unpremultiply:
    vpxor ymm5, ymm5, ymm5
.Lunpremul:
    vpmovzxbd ymm0, qword ptr [rcx]
    vpshufd ymm1, ymm0, 255
    vpcmpeqd ymm4, ymm1, ymm5
    vpmaxud ymm1, ymm1, [rip + .Lalpha_one32]
    vpslld ymm2, ymm0, 8
    vpsubd ymm2, ymm2, ymm0
    vpsrld ymm3, ymm1, 1
    vpaddd ymm2, ymm2, ymm3
    vcvtdq2ps ymm1, ymm1
    vcvtdq2ps ymm2, ymm2
    vdivps ymm2, ymm2, ymm1
    vcvttps2dq ymm2, ymm2
    vpblendd ymm2, ymm2, ymm0, 0x88
    vpblendvb ymm2, ymm2, ymm0, ymm4
    vextracti128 xmm3, ymm2, 1
    vpackssdw xmm2, xmm2, xmm3
    vpackuswb xmm2, xmm2, xmm2
    vmovq [rcx], xmm2
    add rcx, 8
    sub rdx, 8
    jnz .Lunpremul
    vzeroupper
    ret
