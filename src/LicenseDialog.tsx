import { useEffect, useRef, useState } from "react";
import { api, errText } from "./api";
import { Modal } from "./dialogs";
import { findInReadme, readmeSections } from "./readme";

export default function LicenseDialog({ onClose }: { onClose: () => void }) {
  const [sections, setSections] = useState<ReturnType<typeof readmeSections>>([]);
  const [index, setIndex] = useState(0);
  const [query, setQuery] = useState("");
  const [match, setMatch] = useState<ReturnType<typeof findInReadme>>(null);
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const mark = useRef<HTMLElement>(null);
  const text = sections[index]?.text ?? "";

  useEffect(() => {
    let active = true;
    api.readmeText().then(
      (contents) => { if (active) setSections(readmeSections(contents)); },
      (e) => { if (active) setError(errText(e)); },
    );
    return () => { active = false; };
  }, []);

  useEffect(() => {
    if (match) mark.current?.scrollIntoView({ block: "center" });
  }, [match]);

  function find() {
    const next = findInReadme(sections, query, index, match?.end ?? 0);
    if (next) setIndex(next.index);
    setMatch(next);
    setMessage(next ? "" : "일치하는 내용이 없습니다.");
  }

  async function save() {
    setBusy(true);
    setError("");
    setMessage("");
    try {
      if (await api.saveReadme()) setMessage("전체 문서를 저장했습니다.");
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal title="오픈소스 라이선스" wide className="license-modal" onClose={onClose}>
      {sections.length > 0 ? (
        <>
          <div className="row">
            <select
              aria-label="문서 항목"
              value={index}
              onChange={(e) => {
                setIndex(Number(e.target.value));
                setMatch(null);
                setMessage("");
              }}
            >
              {sections.map((section, i) => <option key={i} value={i}>{section.title}</option>)}
            </select>
            <input
              autoFocus
              aria-label="문서 전체에서 찾기"
              placeholder="문서 전체에서 찾기"
              value={query}
              onChange={(e) => {
                setQuery(e.target.value);
                setMatch(null);
                setMessage("");
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.nativeEvent.isComposing && query.trim()) find();
              }}
            />
            <button onClick={find} disabled={!query.trim()}>{match ? "다음 찾기" : "찾기"}</button>
          </div>
          <pre key={index} tabIndex={0} aria-label={sections[index].title}>
            {match ? <>{text.slice(0, match.start)}<mark ref={mark}>{text.slice(match.start, match.end)}</mark>{text.slice(match.end)}</> : text}
          </pre>
        </>
      ) : !error && <p className="hint">문서를 불러오는 중…</p>}
      {error && <p className="error" role="alert">{error}</p>}
      <div className="modal-foot">
        <span className="hint grow" role="status">{message}</span>
        <button disabled={busy || !sections.length} onClick={save}>{busy ? "저장 중…" : "README.txt 저장…"}</button>
        <button className="primary" onClick={onClose}>닫기</button>
      </div>
    </Modal>
  );
}
