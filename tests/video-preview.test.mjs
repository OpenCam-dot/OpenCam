import test from "node:test";
import assert from "node:assert/strict";
import { filePreviewModes, readEndFrame } from "../src/videoPreview.ts";
import { VIDEO_EXTS } from "../src/dropHandling.ts";

test("파일 관리에서 크거나 웹뷰가 재생하지 못하는 동영상은 첫 장면만 읽는다", () => {
  const limit = 100 * 1024 * 1024;
  for (const ext of VIDEO_EXTS) {
    const path = `D:\\내 영상\\화면.테스트.${ext.toUpperCase()}`;
    assert.deepEqual(filePreviewModes(path, limit + 1), ["frame"]);
    const first = ext === "avif" ? ["image"] : ["mp4", "webm"].includes(ext) ? ["video"] : [];
    assert.deepEqual(filePreviewModes(path, limit), [...first, "frame"]);
  }
  for (const ext of ["mov", "avi", "mkv"]) {
    assert.deepEqual(filePreviewModes(`작은.${ext}`, 512), ["frame"]);
  }
});

test("파일 관리에서 일반 그림은 영상으로 읽지 않고 실패해도 반복하지 않는다", () => {
  for (const ext of ["png", "gif", "apng", "webp", "jpg", "jpeg", "bmp"]) {
    assert.deepEqual(filePreviewModes(`화면.${ext}`, 512), ["image"]);
    assert.deepEqual(filePreviewModes(`화면.${ext}`, 101 * 1024 * 1024), []);
  }
});

test("느린 영상과 빠른 영상 모두 구간이 끝나기 직전의 장면을 고른다", async () => {
  for (const fps of [1, 5, 10, 15, 24, 25, 30, 60, 120]) {
    for (const end of [100, 2500, 7000]) {
      const index = await readEndFrame(end, fps, async (ms) => Math.ceil(ms * fps / 1000));
      assert.equal(index, Math.ceil(end * fps / 1000) - 1);
    }
  }
});

test("반올림된 영상 길이 때문에 끝 장면을 놓치면 조금 앞에서 다시 찾는다", async () => {
  const calls = [];
  const result = await readEndFrame(70, 30, async (ms) => {
    calls.push(ms);
    if (ms > 1000 / 30) throw new Error("장면이 없습니다");
    return "두 번째 장면";
  });
  assert.deepEqual(calls, [36, 20]);
  assert.equal(result, "두 번째 장면");
});

test("한 장보다 짧으면 처음부터 읽고, 읽기 실패를 무한히 반복하지 않는다", async () => {
  const calls = [];
  const fail = async (ms) => {
    calls.push(ms);
    throw new Error("읽기 실패");
  };
  await assert.rejects(readEndFrame(10, 10, fail), /읽기 실패/);
  await assert.rejects(readEndFrame(1000, 10, fail), /읽기 실패/);
  assert.deepEqual(calls, [0, 900, 850]);
});
