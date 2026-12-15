export interface ReadmeSection {
  title: string;
  text: string;
}

/** 배포용 README의 목차와 본문을 같은 제목으로 표시한다. */
export function readmeSections(text: string): ReadmeSection[] {
  const parts = text.split(/^===== \[\d+\] (.+) =====$/gm);
  const sections = [{ title: "사용 안내와 목차", text: parts[0].trim() }];
  for (let i = 1; i < parts.length; i += 2) {
    sections.push({ title: parts[i], text: parts[i + 1].trim() });
  }
  return sections;
}

/** 선택한 항목부터 끝까지 찾고, 남은 앞부분도 한 번 찾는다. */
export function findInReadme(sections: ReadmeSection[], query: string, section: number, from: number) {
  if (!query.trim()) return null;
  const pattern = new RegExp(query.trim().replace(/[.*+?^{}()|[\]\\]/g, "\\$&"), "giu");
  for (let i = 0; i <= sections.length; i++) {
    const index = (section + i) % sections.length;
    pattern.lastIndex = i === 0 ? from : 0;
    const result = pattern.exec(sections[index].text);
    if (result) return { index, start: result.index, end: pattern.lastIndex };
  }
  return null;
}
