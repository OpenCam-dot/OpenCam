# 0 비네팅, 1 배경 흐림, 2 확대 그림자. 가로·세로 거리의 제곱을 더한다.
vbroadcastss ymm8, [r11]
vbroadcastss ymm9, [r11 + 4]
vbroadcastss ymm10, [r11 + 8]
vbroadcastss ymm11, [r11 + 12]
vbroadcastss ymm12, [r11 + 16]
vbroadcastss ymm13, [r11 + 20]
vbroadcastss ymm14, [r11 + 24]
vbroadcastss ymm15, [r11 + 28]
vpcmpeqd ymm7, ymm7, ymm7
vpsrld ymm7, ymm7, 24
vpxor ymm6, ymm6, ymm6
2:
vaddps ymm0, ymm8, [rdx]
vsqrtps ymm0, ymm0
.if {mode} == 0
    vdivps ymm0, ymm0, ymm9
    vsubps ymm0, ymm0, ymm12
    vdivps ymm0, ymm0, ymm13
.elseif {mode} == 1
    vsubps ymm0, ymm0, ymm11
    vdivps ymm0, ymm0, ymm9
.else
    vdivps ymm0, ymm0, ymm9
    vsubps ymm0, ymm11, ymm0
.endif
vmaxps ymm0, ymm6, ymm0
vminps ymm0, ymm11, ymm0
vmulps ymm1, ymm10, ymm0
vmulps ymm1, ymm1, ymm0
.if {mode} != 2
    vaddps ymm2, ymm0, ymm0
    vsubps ymm2, ymm14, ymm2
    vmulps ymm1, ymm1, ymm2
.endif
.if {mode} != 1
    vsubps ymm1, ymm11, ymm1
.else
    # 초점 안은 원본 그대로다. 모두 흐린 구간은 RGB만 복사하고 원본 알파를 유지한다.
    vptest ymm1, ymm1
    jz 3f
    vcmpps ymm2, ymm1, ymm11, 0
    vmovmskps eax, ymm2
    cmp eax, 255
    jne 4f
    vpslld ymm2, ymm7, 24
    vmovdqu ymm0, [r9]
    vpblendvb ymm2, ymm0, [rcx], ymm2
    jmp 5f
4:
.endif

# RGB만 바꾸고 원본 알파를 남긴다. 반올림은 정수 부분과 소수 부분을 나눠 처리한다.
vmovdqu ymm0, [rcx]
vpsrld ymm2, ymm0, 24
vpslld ymm2, ymm2, 24
.irp bit, 0, 8, 16
    vpsrld ymm3, ymm0, \bit
    vpand ymm3, ymm3, ymm7
    vcvtdq2ps ymm3, ymm3
.if {mode} == 1
    vmovdqu ymm4, [r9]
    vpsrld ymm4, ymm4, \bit
    vpand ymm4, ymm4, ymm7
    vcvtdq2ps ymm4, ymm4
    vsubps ymm4, ymm4, ymm3
    vmulps ymm4, ymm4, ymm1
    vaddps ymm3, ymm3, ymm4
.else
    vmulps ymm3, ymm3, ymm1
.endif
    vcvttps2dq ymm4, ymm3
    vcvtdq2ps ymm5, ymm4
    vsubps ymm3, ymm3, ymm5
    vcmpps ymm3, ymm3, ymm15, 13
    vpsubd ymm4, ymm4, ymm3
    vpslld ymm4, ymm4, \bit
    vpor ymm2, ymm2, ymm4
.endr
5:
vmovdqu [rcx], ymm2
.if {mode} == 1
3:
    add r9, 32
.endif
add rcx, 32
add rdx, 32
sub r8, 8
jnz 2b
