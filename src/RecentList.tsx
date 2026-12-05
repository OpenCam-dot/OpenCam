// 빈 편집 화면의 "최근 파일" 목록: 방금 저장했거나 열었던 파일을 다시 연다.

import { listen } from "@tauri-apps/api/event";
import { IconFile, IconX } from "@tabler/icons-react";
import { useCallback, useEffect, useState } from "react";
import { api, formatBytes, formatFileDate, RecentItem } from "./api";

export default function RecentList({
  busy,
  onOpen,
}: {
  busy: boolean;
  onOpen: (path: string) => void;
}) {
  const [items, setItems] = useState<RecentItem[]>([]);
  const refresh = useCallback(() => {
    api.recentList().then(setItems, () => setItems([]));
  }, []);
  useEffect(() => {
    refresh();
    const un = listen("project-changed", refresh);
    return () => {
      un.then((f) => f());
    };
  }, [refresh]);

  if (items.length === 0) return null;
  const remove = async (path: string) => {
    await api.removeRecentFile(path).catch(() => {});
    refresh();
  };
  const clearAll = async () => {
    await api.clearRecentFiles().catch(() => {});
    refresh();
  };

  return (
    <section className="recent-list">
      <div className="recent-head">
        <h3>최근 파일</h3>
        <button className="ghost" disabled={busy} onClick={() => void clearAll()}>
          전체 비우기
        </button>
      </div>
      {items.map((it) => (
        <div className="recent-item" key={it.path}>
          <button className="recent-open ghost" disabled={busy} onClick={() => onOpen(it.path)} title={it.path}>
            <IconFile size={16} />
            <span className="recent-name">{it.name}</span>
            <span className="recent-meta">
              {formatBytes(it.size)} · {formatFileDate(it.modifiedMs)}
            </span>
          </button>
          <button className="ghost icon" disabled={busy} onClick={() => void remove(it.path)} title="목록에서 빼기">
            <IconX size={16} />
          </button>
        </div>
      ))}
    </section>
  );
}
