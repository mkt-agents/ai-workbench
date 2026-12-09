/** Highlight literal search terms without interpreting user text as a pattern or HTML. */
export default function PromptMatch({ text, query }: { text: string; query: string }) {
  const words = [...new Set(query.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean))].sort((a, b) => b.length - a.length);
  if (!words.length) return <>{text}</>;
  const lower = text.toLocaleLowerCase();
  const parts: { text: string; hit: boolean }[] = [];
  let cursor = 0;
  while (cursor < text.length) {
    let next = text.length, matched = "";
    for (const word of words) {
      const index = lower.indexOf(word, cursor);
      if (index >= 0 && index < next) { next = index; matched = word; }
    }
    if (next > cursor) parts.push({ text: text.slice(cursor, next), hit: false });
    if (!matched) break;
    parts.push({ text: text.slice(next, next + matched.length), hit: true });
    cursor = next + matched.length;
  }
  return <>{parts.map((part, index) => part.hit ? <mark className="pl-search-match" key={index}>{part.text}</mark> : part.text)}</>;
}
