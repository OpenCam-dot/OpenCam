import test from "node:test";
import assert from "node:assert/strict";
import { TIMER_PRESETS, recordingTime, remainingTime, timerFields, timerLabel, timerSeconds } from "../src/recorderTime.ts";

test("무제한과 5분을 구분하고 목록에서 고른 시간은 직접 입력해도 같다", () => {
  assert.equal(timerLabel(null), "무제한");
  assert.ok(TIMER_PRESETS.includes(300));
  assert.equal(timerLabel(300), "5분");
  assert.equal(timerLabel(30), "30초");
  assert.equal(timerLabel(3600), "1시간");
  assert.equal(timerLabel(3723), "1:02:03");
  for (const sec of [...TIMER_PRESETS, 1, 65, 359999]) assert.equal(timerSeconds(timerFields(sec)), sec);
});

test("직접 입력은 빈 칸을 0으로 보고 0초나 잘못된 값은 거부한다", () => {
  assert.equal(timerSeconds({ hours: "", minutes: "05", seconds: "" }), 300);
  for (const value of ["", "0", "-1", "1.1", "60", "1e", "100"]) {
    assert.equal(timerSeconds({ hours: "", minutes: value, seconds: "" }), null);
  }
  assert.equal(timerSeconds({ hours: "1", minutes: "0", seconds: "60" }), null);
  assert.equal(timerSeconds(timerFields(360000)), null);
});

test("남은 시간은 타이머가 끝나는 순간에만 0이 된다", () => {
  assert.equal(remainingTime(3_600_000), "1:00:00");
  assert.equal(remainingTime(299_900), "05:00");
  assert.equal(remainingTime(299_000), "04:59");
  assert.equal(remainingTime(1), "00:01");
  assert.equal(remainingTime(-1), "00:00");
});

test("분과 시간 경계에서 표시가 넘어가고 하루를 넘겨도 누적한다", () => {
  assert.equal(recordingTime(59_999), "00:59.9");
  assert.equal(recordingTime(60_000), "01:00.0");
  assert.equal(recordingTime(3_599_999), "59:59.9");
  assert.equal(recordingTime(3_600_000), "1:00:00");
  assert.equal(recordingTime(90_000_000), "25:00:00");
});
