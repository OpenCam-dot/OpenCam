// cmdutils.h가 main 매크로를 해제하므로 먼저 읽고 나서 진입점 이름을 바꾼다.
#include "fftools/cmdutils.h"
int opencam_media_main(int argc, char **argv);
#define main opencam_media_main
