import { extOf, VIDEO_EXTS } from "./dropHandling.ts";

type PreviewMode = "image" | "video" | "frame";

/** 파일 관리에서 시도할 순서. 큰 동영상은 파일 전체를 읽지 않고 한 장면만 받는다. */
export function filePreviewModes(path: string, size: number): PreviewMode[] {
  const ext = extOf(path);
  const small = size <= 100 * 1024 * 1024; // file_bytes와 같은 한도
  if (!VIDEO_EXTS.includes(ext)) return small ? ["image"] : [];
  if (small && (ext === "mp4" || ext === "webm")) return ["video", "frame"];
  if (small && ext === "avif") return ["image", "frame"];
  return ["frame"];
}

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
