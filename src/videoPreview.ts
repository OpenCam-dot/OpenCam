/** 동영상에서 끝 시각 직전의 한 장을 읽는다. ffmpeg는 요청한 시각부터 처음 나타나는 장면을 준다. */
export async function readEndFrame(endMs: number, fps: number, read: (ms: number) => Promise<ArrayBuffer>) {
  const frameMs = 1000 / fps;
  const at = Math.max(0, Math.floor(endMs - frameMs));
  try {
    return await read(at);
  } catch (error) {
    if (!at) throw error;
    // 파일 길이가 반올림돼 마지막 장을 지나쳤을 수 있다. 반 프레임만 더 앞에서 다시 찾는다.
    return read(Math.max(0, Math.floor(endMs - frameMs * 1.5)));
  }
}
