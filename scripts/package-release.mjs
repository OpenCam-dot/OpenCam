// `npm run tauri build`로 만든 결과를 GitHub 릴리스에 올릴 파일로 묶는다.
//   npm run tauri build
//   node scripts/package-release.mjs
// 설치 파일과 포터블, 내장 영상 도구 소스, SHA256SUMS.txt를 publish 폴더에 모은다.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const version = JSON.parse(readFileSync(join(root, "src-tauri", "tauri.conf.json"), "utf8")).version;
// 버전은 세 곳에 적혀 있다. 하나라도 다르면(올리다 빠뜨림) 엉뚱한 번호로 묶이므로 여기서 멈춘다.
const others = {
  "package.json": JSON.parse(readFileSync(join(root, "package.json"), "utf8")).version,
  "src-tauri/Cargo.toml": /^version\s*=\s*"([^"]+)"/m.exec(readFileSync(join(root, "src-tauri", "Cargo.toml"), "utf8"))?.[1],
};
for (const [file, v] of Object.entries(others)) {
  if (v !== version) throw new Error(`버전이 서로 다릅니다: tauri.conf.json은 ${version}, ${file}은 ${v}`);
}
const release = join(root, "src-tauri", "target", "release");
const setupName = `OpenCam_${version}_x64-setup.exe`;
const zipName = `OpenCam_${version}_x64_portable.zip`;
const sourceName = `OpenCam_${version}_media-source.zip`;
const setup = join(release, "bundle", "nsis", setupName);
if (!existsSync(setup)) throw new Error(`${setupName}이 없습니다. npm run tauri build를 먼저 하세요.`);

execFileSync("python", ["-X", "utf8", "-B", "media/prepare.py", "--sources"], { cwd: root, stdio: "inherit" });
const out = join(release, "publish");
rmSync(out, { recursive: true, force: true });
const stage = join(out, "stage", "OpenCam");
mkdirSync(stage, { recursive: true });

// 포터블: 실행 파일과 라이선스 문서를 OpenCam 폴더 하나에 담는다
copyFileSync(join(release, "opencam.exe"), join(stage, "OpenCam.exe"));
copyFileSync(join(root, "LICENSE"), join(stage, "LICENSE.txt"));
copyFileSync(join(root, "media", "NOTICES.txt"), join(stage, "LICENSE-MEDIA.txt"));
copyFileSync(join(root, "THIRD_PARTY_NOTICES.md"), join(stage, "THIRD_PARTY_NOTICES.md"));
copyFileSync(join(root, "THIRD_PARTY_LICENSES.txt"), join(stage, "THIRD_PARTY_LICENSES.txt"));
copyFileSync(join(root, "src-tauri", "models", "LICENSE-ESPCN.txt"), join(stage, "LICENSE-ESPCN.txt"));
writeFileSync(join(stage, "README.txt"), readFileSync(join(root, "scripts", "portable-README.txt"), "utf8").replace("{version}", version));
// Windows에 들어 있는 bsdtar로 zip을 만든다 (Git Bash의 GNU tar는 zip을 못 만든다)
const tar = join(process.env.SystemRoot || "C:\\Windows", "System32", "tar.exe");
execFileSync(tar, ["-a", "-cf", join(out, zipName), "-C", join(out, "stage"), "OpenCam"]);
rmSync(join(out, "stage"), { recursive: true, force: true });
copyFileSync(setup, join(out, setupName));
copyFileSync(join(release, "..", "media", "media-source.zip"), join(out, sourceName));

const sha = (f) => createHash("sha256").update(readFileSync(join(out, f))).digest("hex");
writeFileSync(join(out, "SHA256SUMS.txt"), [setupName, zipName, sourceName].map((f) => `${sha(f)}  ${f}`).join("\n") + "\n");

console.log(`publish/: ${setupName}, ${zipName}, ${sourceName}, SHA256SUMS.txt`);
