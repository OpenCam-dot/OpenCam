// 설치판, 포터블판, 내장 문서와 재조립 묶음이 같은 원문과 순서를 사용한다.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const root = fileURLToPath(new URL("../", import.meta.url));
const intro = "scripts/portable-README.txt";
const sections = [
  ["OpenCam · GNU GPL 3", "LICENSE"],
  ["함께 쓰는 부품과 저작권", "THIRD_PARTY_NOTICES.md"],
  ["FFmpeg와 영상 코덱", "media/NOTICES.txt"],
  ["초해상도 모델 · Apache 2.0", "src-tauri/models/LICENSE-ESPCN.txt"],
  ["Rust와 화면 구성 부품", "THIRD_PARTY_LICENSES.txt"],
];

function read(path) {
  const text = readFileSync(join(root, path), "utf8").replace(/\r\n/g, "\n");
  if (!text.trim()) throw new Error(`비어 있는 배포 문서입니다. ${path}`);
  return text;
}

export function distributionReadme() {
  const { version } = JSON.parse(read("package.json"));
  const parts = [read(intro).replace("{version}", version), "목차"];
  const titles = sections.map(([title], i) => `[${i + 1}] ${title}`);
  parts.push(titles.join("\n"));
  for (const [i, [, path]] of sections.entries()) {
    parts.push(`\n===== ${titles[i]} =====\n`, read(path));
  }
  return parts.join("\n");
}

function writeChanged(file, bytes) {
  if (existsSync(file) && readFileSync(file).equals(bytes)) return;
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, bytes);
}

// Cargo가 Tauri 리소스를 모으기 전에 배포용 문서와 실행 파일에 넣을 압축본을 만든다.
if (process.argv[1] === fileURLToPath(import.meta.url)) {
  for (const path of ["package.json", intro, ...sections.map(([, path]) => path)]) {
    console.log(`cargo:rerun-if-changed=../${path}`);
  }
  const bytes = Buffer.from(distributionReadme());
  writeChanged(join(root, "src-tauri/target/distribution/README.txt"), bytes);
  writeChanged(join(process.argv[2], "README.txt.gz"), gzipSync(bytes, { level: 9 }));
}
