/** Hosts text helpers shared by the workspace and its editor. */
export function hostsStats(content: string) {
  let active = 0;
  let comments = 0;
  for (const line of content.split("\n")) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    if (trimmed.startsWith("#")) comments += 1;
    else active += 1;
  }
  return { active, comments };
}

export function normalizeHosts(content: string) {
  return content.replace(/\r\n?/g, "\n").trim();
}

export function formatHostBackup(name: string) {
  const match = /^hosts-(\d{4})(\d{2})(\d{2})-(\d{2})(\d{2})(\d{2})\.bak$/.exec(
    name,
  );
  return match
    ? `${match[1]}-${match[2]}-${match[3]} ${match[4]}:${match[5]}:${match[6]}`
    : name;
}

export function toggleHostsComments(
  text: string,
  selectionStart: number,
  selectionEnd: number,
) {
  const start = text.lastIndexOf("\n", selectionStart - 1) + 1;
  const probe =
    selectionEnd > selectionStart && text[selectionEnd - 1] === "\n"
      ? selectionEnd - 1
      : selectionEnd;
  const newline = text.indexOf("\n", probe);
  const end = newline === -1 ? text.length : newline;
  const lines = text.slice(start, end).split("\n");
  const filled = lines.filter((line) => line.trim());
  const uncomment =
    filled.length > 0 &&
    filled.every((line) => line.trimStart().startsWith("#"));
  const next = lines
    .map((line) => {
      if (!line.trim()) return line;
      return uncomment ? line.replace(/^(\s*)#\s?/, "$1") : `# ${line}`;
    })
    .join("\n");
  return {
    text: text.slice(0, start) + next + text.slice(end),
    start,
    end: start + next.length,
  };
}
