# 가중치 64개씩 곱해 더한다. 실수 묶음마다 읽기와 쓰기를 한 번씩만 한다.
.irp i, 0,1,2,3,4,5,6,7
    vmovups ymm\i, [rcx + 32 * \i]
.endr
2:
test dword ptr [rdx], 0x7fffffff
jz 3f
vbroadcastss ymm8, [rdx]
.irp i, 0,1,2,3,4,5,6,7
    vmulps ymm9, ymm8, [r8 + 32 * \i]
    vaddps ymm\i, ymm\i, ymm9
.endr
3:
add rdx, 4
add r8, 256
dec r9
jnz 2b
.irp i, 0,1,2,3,4,5,6,7
    vmovups [rcx + 32 * \i], ymm\i
.endr
