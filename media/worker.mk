# FFmpeg의 명령 처리 부분을 실행 파일로 만들지 않고 본체에 연결한다.
include Makefile

fftools/ffmpeg.o: CFLAGS += -include ../../../../media/entry.h
fftools/ffmpeg.o: ../../../../media/entry.h
fftools/cmdutils.o: CFLAGS += -include ../../../../media/arguments.h
fftools/cmdutils.o: ../../../../media/arguments.h

.PHONY: opencam
opencam: $(filter-out fftools/fftoolsres.o,$(OBJS-ffmpeg)) $(FF_STATIC_DEP_LIBS)
	$(AR) rcs ../out/worker.a $(filter %.o,$^)
