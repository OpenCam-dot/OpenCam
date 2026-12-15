import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { distributionReadme } from "../scripts/readme.mjs";
import { findInReadme, readmeSections } from "../src/readme.ts";

const read = (path) => readFileSync(new URL("../" + path, import.meta.url), "utf8").replace(/\r\n/g, "\n");
const readme = distributionReadme();
const sections = readmeSections(readme);

test("안내와 다섯 원문의 전체 내용이 내장 문서의 각 항목에 들어간다", () => {
  const version = JSON.parse(read("package.json")).version;
  assert.ok(readme.startsWith("OpenCam " + version + "\n"));
  const files = ["LICENSE", "THIRD_PARTY_NOTICES.md", "media/NOTICES.txt", "src-tauri/models/LICENSE-ESPCN.txt", "THIRD_PARTY_LICENSES.txt"];
  assert.equal(sections.length, files.length + 1);
  files.forEach((file, i) => {
    const part = sections[i + 1];
    const source = read(file);
    assert.ok(readme.includes(source), file);
    assert.ok(part.text === source.trim(), file);
    assert.ok(sections[0].text.includes("[" + (i + 1) + "] " + part.title));
  });
  assert.deepEqual(JSON.parse(read("src-tauri/tauri.conf.json")).bundle.resources, {
    "target/distribution/README.txt": "README.txt",
  });
});

test("문서 전체에서 부품 이름을 찾아 다음 항목으로 이동하고 끝에서 처음으로 돌아온다", () => {
  const first = findInReadme(sections, " Fabrice Bellard ", 0, 0);
  assert.equal(first.index, 3);
  assert.equal(sections[first.index].text.slice(first.start, first.end), "Fabrice Bellard");
  assert.equal(findInReadme(sections, "@TABLER/icons-react", 3, 0).index, 5);
  assert.equal(findInReadme(sections, "사용 안내", 5, 0).index, 0);
  const list = [{ title: "예시", text: "첫 [1]+. 두 번째 [1]+." }];
  const a = findInReadme(list, "[1]+.", 0, 0);
  const b = findInReadme(list, "[1]+.", 0, a.end);
  assert.ok(b.start > a.start);
  assert.deepEqual(findInReadme(list, "[1]+.", 0, b.end), a);
  assert.equal(findInReadme(list, "[2]+.", 0, 0), null);
  assert.equal(findInReadme(list, " ", 0, 0), null);
});
