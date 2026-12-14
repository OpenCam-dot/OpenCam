import test from "node:test";
import assert from "node:assert/strict";
import { recordingLimit, recordingTime } from "../src/recorderTime.ts";

test("MP4 시간 제한을 풀어도 일반 녹화 시간은 유지한다", () => {
  const s = { recNoTimeLimit: false, recDirectSave: false, recDirectSaveNoTimeLimit: true, maxRecSec: 60 };
  assert.equal(recordingLimit(s), "최대 1분");
  assert.equal(recordingLimit({ ...s, recDirectSave: true }), "시간 제한 없음");
  assert.equal(recordingLimit({ ...s, recDirectSave: true, recDirectSaveNoTimeLimit: false, maxRecSec: 3600 }), "최대 1시간");
  assert.equal(recordingLimit({ ...s, recNoTimeLimit: true }), "시간 제한 없음");
  assert.equal(recordingLimit({ ...s, maxRecSec: 65 }), "최대 65초");
});

test("분과 시간 경계에서 표시가 넘어가고 하루를 넘겨도 누적한다", () => {
  assert.equal(recordingTime(59_999), "00:59.9");
  assert.equal(recordingTime(60_000), "01:00.0");
  assert.equal(recordingTime(3_599_999), "59:59.9");
  assert.equal(recordingTime(3_600_000), "1:00:00");
  assert.equal(recordingTime(90_000_000), "25:00:00");
});
