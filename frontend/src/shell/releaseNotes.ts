// A release's notes as blocks to draw: the headings, bullets and paragraphs
// CHANGELOG.md is written in, and nothing else of Markdown. The text comes
// from GitHub, so it is only ever drawn as text: no HTML and no links.

export type NoteBlock = { kind: "heading" | "paragraph"; text: string } | { kind: "list"; items: string[] };

/** Marks that mean something in Markdown and nothing in a box of text: `code`, **bold**, [words](address). */
function plain(text: string): string {
  return text
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .trim();
}

export function noteBlocks(markdown: string): NoteBlock[] {
  const blocks: NoteBlock[] = [];
  // A line that is none of the others carries on what stands above it, until a blank line.
  let open = false;
  for (const raw of markdown.replace(/<!--[\s\S]*?-->/g, "").split(/\r?\n/)) {
    const line = raw.trim();
    const last = blocks[blocks.length - 1];
    if (line === "") {
      open = false;
      continue;
    }
    const heading = /^#{1,6}\s+(.*)$/.exec(line);
    const bullet = /^[-*+]\s+(.*)$/.exec(line);
    if (heading) {
      blocks.push({ kind: "heading", text: plain(heading[1]) });
      open = false;
    } else if (bullet) {
      if (last?.kind === "list") last.items.push(plain(bullet[1]));
      else blocks.push({ kind: "list", items: [plain(bullet[1])] });
      open = true;
    } else if (open && last?.kind === "list") {
      last.items[last.items.length - 1] += ` ${plain(line)}`;
    } else if (open && last?.kind === "paragraph") {
      last.text += ` ${plain(line)}`;
    } else {
      blocks.push({ kind: "paragraph", text: plain(line) });
      open = true;
    }
  }
  return blocks;
}
