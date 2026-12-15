// Rust에서 작업 모드 표시를 떼고 UTF-8 인수로 넘긴다. Windows 명령줄을 다시 읽지 않는다.
#include "config.h"
#undef HAVE_COMMANDLINETOARGVW
#define HAVE_COMMANDLINETOARGVW 0
