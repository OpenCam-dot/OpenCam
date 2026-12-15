# 원본의 밝기와 색 차이를 구한 뒤 모델 출력으로 밝기만 교체한다.
vbroadcastss ymm7, [r9]
vbroadcastss ymm8, [r9 + 40]
vbroadcastss ymm9, [r9 + 44]
vpcmpeqd ymm10, ymm10, ymm10
vpsrld ymm10, ymm10, 24
vpxor ymm11, ymm11, ymm11
2:
vmovdqu ymm0, [rcx]
.macro oc_rgb_value reg, bit
    vpsrld \reg, ymm0, \bit
    vpand \reg, \reg, ymm10
    vcvtdq2ps \reg, \reg
    vdivps \reg, \reg, ymm7
.endm
oc_rgb_value ymm1, 0
oc_rgb_value ymm2, 8
oc_rgb_value ymm3, 16
.purgem oc_rgb_value
vbroadcastss ymm4, [r9 + 4]
vmulps ymm4, ymm1, ymm4
vbroadcastss ymm5, [r9 + 8]
vmulps ymm5, ymm2, ymm5
vaddps ymm4, ymm4, ymm5
vbroadcastss ymm5, [r9 + 12]
vmulps ymm5, ymm3, ymm5
vaddps ymm4, ymm4, ymm5
vsubps ymm1, ymm1, ymm4
vsubps ymm3, ymm3, ymm4
vbroadcastss ymm5, [r9 + 16]
vmulps ymm1, ymm1, ymm5
vbroadcastss ymm5, [r9 + 20]
vmulps ymm3, ymm3, ymm5

vmaxps ymm4, ymm11, [rdx]
vminps ymm4, ymm8, ymm4
vbroadcastss ymm5, [r9 + 28]
vmulps ymm5, ymm1, ymm5
vsubps ymm2, ymm4, ymm5
vbroadcastss ymm5, [r9 + 32]
vmulps ymm5, ymm3, ymm5
vsubps ymm2, ymm2, ymm5
vbroadcastss ymm5, [r9 + 24]
vmulps ymm1, ymm1, ymm5
vaddps ymm1, ymm4, ymm1
vbroadcastss ymm5, [r9 + 36]
vmulps ymm3, ymm3, ymm5
vaddps ymm3, ymm4, ymm3

# 알파를 그대로 두고 반올림한 세 채널을 제자리에 넣는다.
vpsrld ymm0, ymm0, 24
vpslld ymm0, ymm0, 24
.macro oc_restore_channel reg, bit
    vmulps ymm5, \reg, ymm7
    vcvttps2dq ymm6, ymm5
    vcvtdq2ps ymm4, ymm6
    vsubps ymm5, ymm5, ymm4
    vcmpps ymm5, ymm5, ymm9, 13
    vpsubd ymm6, ymm6, ymm5
    vpmaxsd ymm6, ymm6, ymm11
    vpminsd ymm6, ymm6, ymm10
    vpslld ymm6, ymm6, \bit
    vpor ymm0, ymm0, ymm6
.endm
oc_restore_channel ymm1, 0
oc_restore_channel ymm2, 8
oc_restore_channel ymm3, 16
.purgem oc_restore_channel
vmovdqu [rcx], ymm0
add rcx, 32
add rdx, 32
sub r8, 8
jnz 2b
