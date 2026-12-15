# 화면 x 좌표에서 중심을 뺀다. 원래 f32 연산 순서와 동일하게 곱셈·덧셈을 따로 한다.
vpxor ymm15, ymm15, ymm15
2:
vmovd xmm0, ecx
vpbroadcastd ymm0, xmm0
vpaddd ymm0, ymm0, [r10]
vcvtdq2ps ymm0, ymm0
vbroadcastss ymm1, [rdx + 32]
vaddps ymm0, ymm0, ymm1
vbroadcastss ymm2, [rdx]
vsubps ymm0, ymm0, ymm2
vbroadcastss ymm2, [rdx + 20]
vpxor ymm3, ymm3, ymm3
vpcmpeqd ymm4, ymm4, ymm4
vmovdqa ymm5, ymm4

# 두 축 모두 좌표에서 0.5를 빼고 내림해 이웃 두 칸을 고른다.
# 그림 밖은 투명하게 둔다. 유효 비트와 별도로 인덱스도 양쪽 모두 제한한다.
.macro oc_axis a, b, size, out, low, high
    vbroadcastss ymm6, [rdx + \a]
    vmulps ymm6, ymm6, ymm0
    vbroadcastss ymm7, [rdx + \b]
    vaddps ymm6, ymm6, ymm7
    vdivps ymm6, ymm6, ymm2
    vbroadcastss ymm7, [rdx + \size]
    vmulps ymm8, ymm7, ymm1
    vaddps ymm6, ymm6, ymm8
    vcmpps ymm8, ymm6, ymm3, 29
    vpand ymm5, ymm5, ymm8
    vcmpps ymm8, ymm6, ymm7, 17
    vpand ymm5, ymm5, ymm8
    vsubps ymm6, ymm6, ymm1
    vroundps ymm8, ymm6, 1
    vsubps ymm6, ymm6, ymm8
    vmovaps \out, ymm6
    vcvttps2dq ymm8, ymm8
    vcvttps2dq ymm7, ymm7
    vpaddd ymm7, ymm7, ymm4
    vpmaxsd \low, ymm8, ymm3
    vpminsd \low, \low, ymm7
    vpsubd ymm8, ymm8, ymm4
    vpminsd \high, ymm8, ymm7
    vpmaxsd \high, \high, ymm3
.endm
oc_axis 4, 8, 24, ymm11, ymm9, ymm10
oc_axis 12, 16, 28, ymm12, ymm0, ymm2
.purgem oc_axis
vpor ymm15, ymm15, ymm5
vandps ymm11, ymm11, ymm5
vandps ymm12, ymm12, ymm5
vbroadcastss ymm1, [rdx + 24]
vcvttps2dq ymm1, ymm1
vpmulld ymm0, ymm0, ymm1
vpmulld ymm2, ymm2, ymm1
.macro oc_get_corner dst, row, col
    vpaddd ymm13, \row, \col
    vmovdqa ymm14, ymm5
    vpxor \dst, \dst, \dst
    vpgatherdd \dst, [r9 + ymm13 * 4], ymm14
.endm
oc_get_corner ymm3, ymm0, ymm9
oc_get_corner ymm4, ymm0, ymm10
oc_get_corner ymm6, ymm2, ymm9
oc_get_corner ymm7, ymm2, ymm10
.purgem oc_get_corner

# 꼭짓점별 여덟 칸을 칸별 네 꼭짓점으로 바꾸고 가로·세로 비율을 뒤에 붙인다.
.macro oc_write_pair part, pos
    vpunpck\part\()dq ymm0, ymm3, ymm4
    vpunpck\part\()dq ymm1, ymm6, ymm7
    vpunpcklqdq ymm2, ymm0, ymm1
    vpunpckhqdq ymm8, ymm0, ymm1
    vpunpck\part\()dq ymm9, ymm11, ymm12
    vmovdqu [r8 + \pos], xmm2
    vmovq [r8 + \pos + 16], xmm9
    vmovdqu [r8 + \pos + 24], xmm8
    vmovhps [r8 + \pos + 40], xmm9
    vextracti128 [r8 + \pos + 96], ymm2, 1
    vextracti128 xmm9, ymm9, 1
    vmovq [r8 + \pos + 112], xmm9
    vextracti128 [r8 + \pos + 120], ymm8, 1
    vmovhps [r8 + \pos + 136], xmm9
.endm
oc_write_pair l, 0
oc_write_pair h, 48
.purgem oc_write_pair
add r8, 192
add ecx, 8
sub r11, 8
jnz 2b
vmovmskps eax, ymm15
