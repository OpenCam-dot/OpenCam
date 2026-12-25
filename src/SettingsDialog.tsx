// 설정 창: 왼쪽 탭 목록 + 오른쪽 그 탭의 설정(도구 패널과 같은 부품). 형식별 저장 옵션은 저장 창에 있다.

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { openUrl } from "@tauri-apps/plugin-opener";
import { api, bgrToHex, errText, hexToBgr, Settings } from "./api";
import { Check, Modal } from "./dialogs";
import { alertAsk } from "./ask";
import LicenseDialog from "./LicenseDialog";
import { checkForUpdate, REPO_URL } from "./updater";
import { ColorInput, Field, NumInput, Section } from "./Panel";

/** [탭, 한 줄 설명] */
const TABS = [
  ["일반", "저장 폴더 · 파일 이름"],
  ["녹화", "FPS · 커서 · 녹화 틀"],
  ["편집", "되돌리기 · 프레임 줄이기"],
  ["단축키", "녹화 · 일시정지"],
  ["정보", "버전 · 라이선스"],
] as const;
type Tab = (typeof TABS)[number][0];

interface Props {
  settings: Settings;
  onClose: () => void;
  /** 저장을 누르거나 가져올 파일을 고르기 시작할 때 부른다. 돌려받은 함수를 부를 때까지 편집 창도 닫히지 않는다. */
  onHold: () => () => void;
  /** 저장이나 가져오기의 응답을 기다리나. 앞서 닫힌 설정 창이 보낸 것도 포함한다. */
  saving: boolean;
  /** 저장이나 가져오기를 보내기 직전에 부른다. 편집 창이 그 뒤에 읽은 설정을 가려낸다. 돌려받은 함수는 끝나면 꼭 부른다. */
  onSaving: () => () => void;
  /** 실제로 저장된 항목을 보이고 나머지도 새로 읽는다. 저장하지 못했으면 빈 값으로 불러 실제 설정만 읽는다. */
  onSaved: (changed: Partial<Settings>) => void;
}

export default function SettingsDialog({ settings, onClose, onHold, saving, onSaving, onSaved }: Props) {
  // 이 창에서 직접 고친 항목만 따로 둔다. 나머지는 편집 창이 새로 읽은 값을 그대로 보여 주고 저장할 때 보내지 않는다.
  // 고쳤다가 이전 값으로 되돌린 항목도 사용자가 고른 값이므로 화면에 보이는 대로 저장한다.
  const [edits, setEdits] = useState<Partial<Settings>>({});
  // 저장 결과를 기다리는 항목. 그동안 새로 고친 항목(edits)과 나눠 두어야 저장된 것만 뺄 수 있다.
  const [sending, setSending] = useState<Partial<Settings> | null>(null);
  /** 저장이나 가져오기를 누른 뒤 새로 고친 항목. 응답을 기다린 함수는 그 뒤의 edits를 볼 수 없어 따로 적어 둔다. */
  const editedSince = useRef<Partial<Settings>>({});
  /** 설정 가져오기를 누르고 끝날 때까지. 저장과 겹치면 늦게 끝난 쪽이 다른 쪽을 덮으므로 한 번에 하나만 한다. */
  const [importing, setImporting] = useState(false);
  /** 이 창의 저장·가져오기가 끝날 때까지 창을 닫지 않는다. 그사이 고친 값과 결과 안내를 잃지 않게 한다. */
  const waiting = sending !== null || importing;
  const blocked = saving || waiting;
  /** 이 창이 아직 떠 있나. 새 녹화 등으로 편집 창이 먼저 닫았으면 늦은 응답이 다음 창을 닫지 않게 한다. */
  const shown = useRef(true);
  /** 편집 창 닫기를 다시 허용하는 함수. 요청이 끝나거나 이 창이 먼저 닫히면 부른다. 두 번 불러도 된다. */
  const release = useRef<(() => void) | null>(null);
  const picked: Partial<Settings> = { ...sending, ...edits };
  // 녹음은 MP4 저장이 켜져 있어야 고를 수 있다. 그사이 다른 창이 MP4 저장을 껐어도 화면에 보이던 대로 함께 켠다.
  const changes: Partial<Settings> = picked.recDirectSaveAudio ? { ...picked, recDirectSave: true } : picked;
  const s: Settings = { ...settings, ...changes };
  const [tab, setTab] = useState<Tab>("일반");
  const [error, setError] = useState<string | null>(null);
  const [version, setVersion] = useState("");
  const [checking, setChecking] = useState(false);
  const [licenses, setLicenses] = useState(false);
  const [autoMb, setAutoMb] = useState<number | null>(null);

  useLayoutEffect(() => {
    shown.current = true;
    return () => {
      shown.current = false;
      release.current?.();
    };
  }, []);

  useEffect(() => {
    getVersion().then(setVersion);
  }, []);

  useEffect(() => {
    if (tab !== "녹화" || !s.autoEditMemory) return;
    let active = true;
    setAutoMb(null);
    api.autoEditMemoryMb().then((mb) => { if (active) setAutoMb(mb); }).catch(() => {});
    return () => { active = false; };
  }, [tab, s.autoEditMemory]);

  const set = <K extends keyof Settings>(k: K, v: Settings[K]) => {
    editedSince.current = { ...editedSince.current, [k]: v };
    setEdits((cur) => ({ ...cur, [k]: v }));
  };
  const num = (k: keyof Settings, lo: number, hi: number) => (v: number) =>
    Number.isFinite(v) && set(k, Math.max(lo, Math.min(hi, Math.round(v))) as never);
  // 색 설정은 BGR 숫자로 저장된다
  const color = (label: string, k: keyof Settings, disabled?: boolean) => (
    <ColorInput label={label} value={bgrToHex(s[k] as number)} disabled={disabled} onChange={(v) => set(k, hexToBgr(v) as never)} />
  );

  const save = async () => {
    if (blocked) return;
    const patch = changes;
    setSending(edits);
    setEdits({});
    editedSince.current = {};
    release.current = onHold();
    const end = onSaving();
    try {
      // 고친 것이 없어도 보낸다. 앞서 등록하지 못한 단축키를 다시 등록해 볼 수 있다.
      const hotkeyError = await api.saveSettings(patch);
      // 단축키 등록만 실패했어도 설정은 저장됐다. 저장한 항목을 다시 보내 그사이 다른 창이 바꾼 값을 덮지 않는다.
      setSending(null);
      onSaved(patch);
      if (hotkeyError) setError(hotkeyError);
      // 기다리는 동안 새로 고친 값은 아직 저장하지 않았다. 창을 닫으면 사라지므로 남겨 두고 알린다.
      else if (Object.keys(editedSince.current).length) setError("앞서 고친 값은 저장했습니다. 저장하는 동안 고친 값은 저장을 다시 눌러 주세요");
      else if (shown.current) onClose();
    } catch (e) {
      // 저장하지 못한 입력은 남긴다. 녹음 켜기는 다른 설정을 저장할 때 저절로 켜지지 않게 빼고, 다시 고르게 한다.
      const { recDirectSaveAudio: sound, ...rest } = edits;
      setSending(null);
      setEdits((cur) => ({ ...(sound ? rest : edits), ...cur }));
      setError(sound ? `저장하지 못했습니다. 소리를 녹음하려면 녹화 탭에서 다시 켜 주세요 (${errText(e)})` : errText(e));
      onSaved({});
    } finally {
      end();
      release.current?.();
    }
  };

  return (
    <Modal title="설정" onClose={onClose} cancelOnly={waiting} className="pane-modal">
      <div className="pane-grid">
        <div className="pane-nav" role="tablist" aria-label="설정 종류">
          {TABS.map(([t, desc]) => (
            <button key={t} role="tab" aria-selected={t === tab} className={t === tab ? "on" : ""} onClick={() => setTab(t)}>
              <span>{t}</span>
              <small>{desc}</small>
            </button>
          ))}
        </div>

        <div className="pane-right">
          <div className="pane-body settings-body">
            {tab === "일반" && (
              <>
                <Section title="저장">
                  <Field label="저장 폴더">
                    <input className="path" value={s.outputDir} onChange={(e) => set("outputDir", e.target.value)} />
                    <button
                      onClick={async () => {
                        const d = await api.pickFolder(s.outputDir);
                        if (d) set("outputDir", d);
                      }}
                    >
                      찾아보기…
                    </button>
                  </Field>
                  <Field label="파일 이름 규칙">
                    <input className="path" value={s.fileNameRule} onChange={(e) => set("fileNameRule", e.target.value)} />
                  </Field>
                  <p className="hint">%Y 년, %m 월, %d 일, %H 시, %M 분, %S 초</p>
                </Section>
                <Section title="동작">
                  <Check label="녹화 틀을 항상 위에" checked={s.alwaysOnTop} onChange={(v) => set("alwaysOnTop", v)} />
                  <Check label="파일을 지울 때 휴지통으로" checked={s.deleteToRecycleBin} onChange={(v) => set("deleteToRecycleBin", v)} />
                  <Check label="켤 때 새 버전 확인 (GitHub에 접속)" checked={s.checkUpdates} onChange={(v) => set("checkUpdates", v)} />
                  <Check label="작업 자동 저장 (비정상 종료 시 복구)" checked={s.autoRecovery} onChange={(v) => set("autoRecovery", v)} />
                  <p className="hint">정상 종료하면 이번 작업의 임시 파일을 지웁니다. 복구 목록에 남은 작업은 직접 버릴 때까지 PC에 보관합니다.</p>
                  <Check
                    label="저장하지 않은 녹화·편집 내용을 버릴 때 묻지 않기"
                    checked={s.doNotAskDiscardRecording}
                    onChange={(v) => set("doNotAskDiscardRecording", v)}
                  />
                  <Check label="50 FPS 넘는 GIF 저장 경고 안 함" checked={s.doNotAskGif50fps} onChange={(v) => set("doNotAskGif50fps", v)} />
                </Section>
                <Section title="설정 파일">
                  <div className="row">
                    <button
                      onClick={async () => {
                        try {
                          const p = await api.pickSaveFile("opencam-settings.json", [["OpenCam 설정", ["json"]]]);
                          if (!p) return;
                          await api.exportSettings(p, s);
                          setError(null);
                          alertAsk("모든 환경 설정을 내보냈습니다.");
                        } catch (e) {
                          setError(errText(e));
                        }
                      }}
                    >
                      모든 환경 설정 내보내기
                    </button>
                    <button
                      disabled={blocked}
                      onClick={async () => {
                        if (blocked) return;
                        setImporting(true);
                        editedSince.current = {};
                        release.current = onHold();
                        let end: (() => void) | undefined;
                        try {
                          const p = await api.pickFile([["OpenCam 설정", ["json"]]]);
                          // 파일을 고르는 사이 창이 닫혔으면 다음 설정 창의 저장과 겹치지 않게 시작하지 않는다.
                          if (!p || !shown.current) return;
                          end = onSaving();
                          const { settings: next, hotkeyError } = await api.importSettings(p);
                          // 단축키 등록만 실패했어도 가져온 설정은 이미 쓰이고 있다. 고치던 값은 버리고 기다리는 동안 고친 값만 남긴다.
                          setEdits(editedSince.current);
                          onSaved(next);
                          setError(hotkeyError);
                          if (!hotkeyError) alertAsk("설정 정보를 가져왔습니다.");
                        } catch (e) {
                          // 가져오지 못했으면(잘못된 파일 등) 고치던 값을 남긴다.
                          setError(errText(e));
                        } finally {
                          end?.();
                          release.current?.();
                          setImporting(false);
                        }
                      }}
                    >
                      환경 설정 가져오기
                    </button>
                  </div>
                </Section>
              </>
            )}

            {tab === "녹화" && (
              <>
                <Section title="녹화">
                  <Field label="기본 FPS">
                    <NumInput value={s.fps} min={1} max={100} unit="FPS" label="기본 FPS" onChange={num("fps", 1, 100)} />
                  </Field>
                  <Field label="시작 카운트다운">
                    <select
                      aria-label="녹화 시작 카운트다운"
                      value={s.recCountdownSec}
                      onChange={(e) => set("recCountdownSec", Number(e.target.value))}
                    >
                      <option value={0}>끄기</option>
                      <option value={3}>3초</option>
                      <option value={5}>5초</option>
                    </select>
                  </Field>
                  <Field label="편집 메모리 한도">
                    <select
                      aria-label="편집 메모리 한도 방식"
                      value={s.autoEditMemory ? "auto" : "manual"}
                      onChange={(e) => set("autoEditMemory", e.target.value === "auto")}
                    >
                      <option value="auto">자동</option>
                      <option value="manual">직접 입력</option>
                    </select>
                    {s.autoEditMemory ? (
                      autoMb !== null && <span>현재 기준 약 {autoMb.toLocaleString("ko-KR")}MB</span>
                    ) : (
                      <NumInput
                        value={s.maxEditMemoryMb}
                        min={64}
                        max={65536}
                        unit="MB"
                        label="편집 메모리 한도"
                        wide
                        onChange={num("maxEditMemoryMb", 64, 65536)}
                      />
                    )}
                  </Field>
                  {s.autoEditMemory && <p className="hint">작업을 시작할 때 PC의 전체 메모리와 남은 메모리에 맞춰 한도를 정합니다.</p>}
                  <Check label="화면 변화 없으면 프레임 합치기" checked={s.skipSameFrame} onChange={(v) => set("skipSameFrame", v)} />
                  <Check
                    label="녹화 중 다른 창에서도 Ctrl+S로 화면 저장"
                    checked={s.recGlobalSnapshotHotkey}
                    onChange={(v) => set("recGlobalSnapshotHotkey", v)}
                  />
                  <p className="hint">켜면 녹화 중 Ctrl+S가 OpenCam에 전달되어 다른 프로그램의 저장 단축키가 동작하지 않습니다.</p>
                  <Check
                    label="녹화가 끝나면 저장 창 없이 바로 편집하기"
                    checked={s.gotoEditAfterRecording}
                    onChange={(v) => set("gotoEditAfterRecording", v)}
                  />
                </Section>
                <Section title="MP4 인코딩">
                  <Check label="녹화와 편집 저장에 GPU 우선 사용" checked={s.mp4Gpu} onChange={(v) => set("mp4Gpu", v)} />
                  <p className="hint">MP4 저장을 시작할 때 GPU를 시험합니다. 사용할 수 없으면 CPU로 저장합니다. 화질과 파일 크기는 달라질 수 있습니다.</p>
                </Section>
                <Section title="MP4 바로 저장">
                  <Check
                    label="녹화 중 MP4로 바로 저장하기"
                    checked={s.recDirectSave}
                    onChange={(v) => {
                      set("recDirectSave", v);
                      if (!v) set("recDirectSaveAudio", false);
                    }}
                  />
                  <Check
                    label="PC에서 나는 소리도 MP4에 넣기 (편집 창으로 가는 녹화에는 소리가 없습니다)"
                    checked={s.recDirectSaveAudio}
                    disabled={!s.recDirectSave}
                    onChange={(v) => set("recDirectSaveAudio", v)}
                  />
                  <Field label="품질" sub>
                    <NumInput
                      value={s.recDirectSaveQuality}
                      min={1}
                      max={100}
                      label="MP4 저장 품질"
                      disabled={!s.recDirectSave}
                      onChange={num("recDirectSaveQuality", 1, 100)}
                    />
                    <span className="hint">추천값 90</span>
                  </Field>
                  <Check
                    label="저장 후 폴더 열기"
                    checked={s.recDirectSaveOpenFolder}
                    disabled={!s.recDirectSave}
                    onChange={(v) => set("recDirectSaveOpenFolder", v)}
                  />
                  <Check
                    label="MP4만 저장하고 편집용 프레임은 모으지 않기"
                    checked={s.recDirectOnly}
                    disabled={!s.recDirectSave}
                    onChange={(v) => set("recDirectOnly", v)}
                  />
                  {s.recDirectSave && s.recDirectOnly && (
                    <p className="hint">긴 녹화의 메모리 사용이 줄어듭니다. 저장에 실패해도 편집 창에서 복구할 수 없습니다.</p>
                  )}
                  <Check
                    label="편집 메모리 한도에 닿으면 그때부터 MP4만 계속 저장하기"
                    checked={s.recDirectSaveDropFrames}
                    disabled={!s.recDirectSave || s.recDirectOnly}
                    onChange={(v) => set("recDirectSaveDropFrames", v)}
                  />
                  {s.recDirectSave && (
                    <p className="hint">
                      {!s.recDirectOnly && !s.recDirectSaveDropFrames && "편집 메모리 한도에 닿으면 녹화가 멈춥니다. "}
                      남은 저장 공간이 1GB 미만이면 경고하고, 256MB 미만이면 다시 알려 드립니다.
                      {s.recDirectSaveAudio && " 소리를 합칠 때는 완성 파일을 하나 더 만들 공간이 필요합니다."}
                    </p>
                  )}
                </Section>
                <Section title="마우스 커서">
                  <Check label="커서 녹화" checked={s.captureCursor} onChange={(v) => set("captureCursor", v)} />
                  <Field label="커서 강조">
                    <Check label="" checked={s.cursorHighlight} onChange={(v) => set("cursorHighlight", v)} />
                    {color("커서 강조 색", "cursorHighlightColor", !s.cursorHighlight)}
                  </Field>
                  <Field label="클릭 효과">
                    <Check label="" checked={s.cursorClickFx} onChange={(v) => set("cursorClickFx", v)} />
                    {color("왼쪽 클릭 색", "leftClickColor", !s.cursorClickFx)}
                    {color("오른쪽 클릭 색", "rightClickColor", !s.cursorClickFx)}
                  </Field>
                  <p className="hint">클릭 효과 색: 왼쪽 버튼 · 오른쪽 버튼</p>
                </Section>
                <Section title="녹화 틀">
                  <Check
                    label="이동 및 크기 조절 중 녹화 틀을 반투명하게"
                    checked={s.useSemiTransparency}
                    onChange={(v) => set("useSemiTransparency", v)}
                  />
                  <Check label="크기 조절 중 돋보기 사용" checked={s.useMagnifier} onChange={(v) => set("useMagnifier", v)} />
                  <Check label="툴바를 아래에" checked={s.recToolbarBottom} onChange={(v) => set("recToolbarBottom", v)} />
                  <Check label="방향키 이동 가속" checked={s.recArrowKeyAccel} onChange={(v) => set("recArrowKeyAccel", v)} />
                  <Check
                    label="녹화 중에는 방향키 무시"
                    checked={s.ignoreArrowKeysWhileRecording}
                    onChange={(v) => set("ignoreArrowKeysWhileRecording", v)}
                  />
                </Section>
              </>
            )}

            {tab === "편집" && (
              <>
                <Section title="편집">
                  <Check label="되돌리기 사용" checked={s.enableUndo} onChange={(v) => set("enableUndo", v)} />
                  <Check
                    label="프레임 시간을 소수점 3째 자리까지 보여주기"
                    checked={s.frameTime3digit}
                    onChange={(v) => set("frameTime3digit", v)}
                  />
                  <Field label="JPG 내보내기 화질">
                    <NumInput value={s.jpgExportQuality} min={1} max={100} label="JPG 내보내기 화질" onChange={num("jpgExportQuality", 1, 100)} />
                  </Field>
                  <Field label="프레임 썸네일 크기">
                    <select
                      aria-label="프레임 썸네일 크기"
                      value={s.thumbSize}
                      onChange={(e) => set("thumbSize", e.target.value as Settings["thumbSize"])}
                    >
                      <option value="small">작게</option>
                      <option value="medium">보통</option>
                      <option value="large">크게</option>
                    </select>
                  </Field>
                </Section>
                <Section title="프레임 줄이기 기본값">
                  <Field label="유사도">
                    <NumInput value={s.reduceSimilarity} min={0} max={50} unit="%" label="유사도" onChange={num("reduceSimilarity", 0, 50)} />
                  </Field>
                  <Field label="색 차이 허용치">
                    <NumInput value={s.reduceTolerance} min={0} max={30} label="색 차이 허용치" onChange={num("reduceTolerance", 0, 30)} />
                  </Field>
                  <Field label="시간 제한">
                    <Check label="" checked={s.reduceTimeLimit} onChange={(v) => set("reduceTimeLimit", v)} />
                    <NumInput
                      value={s.reduceTimeLimitMs}
                      min={10}
                      unit="ms"
                      label="시간 제한"
                      wide
                      disabled={!s.reduceTimeLimit}
                      onChange={num("reduceTimeLimitMs", 10, 600000)}
                    />
                  </Field>
                  <Check label="재생 속도 유지" checked={s.reduceKeepSpeed} onChange={(v) => set("reduceKeepSpeed", v)} />
                </Section>
                <Section title="재생 진행 막대">
                  <Field label="막대 색">{color("진행 막대 색", "embedProgressColor")}</Field>
                  <Field label="배경 색">{color("진행 막대 배경 색", "embedProgressBgColor")}</Field>
                  <Field label="두께">
                    <NumInput
                      value={s.embedProgressLineWidth}
                      min={1}
                      max={50}
                      unit="px"
                      label="두께"
                      onChange={num("embedProgressLineWidth", 1, 50)}
                    />
                  </Field>
                  <Field label="최소 재생시간">
                    <NumInput value={s.embedProgressMinSec} min={0} unit="초" label="최소 재생시간" onChange={num("embedProgressMinSec", 0, 3600)} />
                  </Field>
                </Section>
              </>
            )}

            {tab === "단축키" && (
              <Section title="단축키">
                <Field label="녹화 / 정지">
                  <input className="path" value={s.hotkeyRecord} onChange={(e) => set("hotkeyRecord", e.target.value)} />
                </Field>
                <Field label="일시정지">
                  <input className="path" value={s.hotkeyPause} onChange={(e) => set("hotkeyPause", e.target.value)} />
                </Field>
                <p className="hint">예: F2, Ctrl+Shift+R, Alt+F9. 비워 두면 단축키를 쓰지 않습니다.</p>
                <Check label="Ctrl+PrtSc로 녹화 / 정지" checked={s.hotkeyCtrlPrtsc} onChange={(v) => set("hotkeyCtrlPrtsc", v)} />
                <p className="hint">켜면 Ctrl+PrtSc가 다른 프로그램 대신 OpenCam에 전달될 수 있습니다.</p>
              </Section>
            )}

            {tab === "정보" && (
              <Section title={`OpenCam ${version}`}>
                <p className="hint">화면 녹화·GIF 편집 프로그램</p>
                <p className="hint">Copyright (C) 2026 JJ · GPL-3.0-or-later</p>
                <div className="row">
                  <button
                    disabled={checking}
                    onClick={async () => {
                      setChecking(true);
                      await checkForUpdate(true);
                      setChecking(false);
                    }}
                  >
                    {checking ? "확인하는 중…" : "새 버전 확인"}
                  </button>
                  <button onClick={() => openUrl(REPO_URL)}>GitHub 페이지</button>
                  <button onClick={() => setLicenses(true)}>오픈소스 라이선스</button>
                </div>
              </Section>
            )}
          </div>
        </div>
      </div>

      <div className="pane-foot">
        {error && <p className="error">{error}</p>}
        <div className="pane-foot-row">
          <span className="grow hint" role="status">{waiting && "저장이나 가져오기가 끝나면 닫을 수 있습니다"}</span>
          <button disabled={waiting} onClick={onClose}>취소</button>
          <button className="primary" disabled={blocked} onClick={save}>
            저장
          </button>
        </div>
      </div>
      {licenses && <LicenseDialog onClose={() => setLicenses(false)} />}
    </Modal>
  );
}
