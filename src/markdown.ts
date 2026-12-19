type MarkdownNode = {
  type: string;
  value?: string;
  children?: MarkdownNode[];
};

// Match CommonMark's right-flanking ambiguity when CJK text directly follows bolded
// text ending with punctuation, e.g. `**“词组”**解释` or `**foo:**解释`.
// Keep closing paired brackets/quotes inside <strong> so symmetrical quotes stay intact.
const ambiguousStrong = /\*\*([^*\r\n]+?)([\p{P}\p{S}]+)\*\*(?=[\p{L}\p{N}])/gu;
const closingPairChars = /^[”’」』】）)\]}》〉]+$/;

export function remarkCjkStrongBoundaries() {
  return (tree: MarkdownNode) => rewriteChildren(tree);
}

function rewriteChildren(parent: MarkdownNode) {
  if (!parent.children || parent.children.length === 0) return;

  let changed = false;
  const children: MarkdownNode[] = [];
  for (const child of parent.children) {
    if (child.type === "text" && child.value && child.value.includes("**")) {
      const rewritten = rewriteAmbiguousStrong(child.value);
      if (rewritten.length !== 1 || rewritten[0].type !== "text") {
        changed = true;
      }
      children.push(...rewritten);
    } else {
      rewriteChildren(child);
      children.push(child);
    }
  }
  if (changed) {
    parent.children = children;
  }
}

function rewriteAmbiguousStrong(value: string): MarkdownNode[] {
  const nodes: MarkdownNode[] = [];
  let cursor = 0;

  for (const match of value.matchAll(ambiguousStrong)) {
    const index = match.index;
    const [source, content, punctuation] = match;
    if (index > cursor) nodes.push({ type: "text", value: value.slice(cursor, index) });
    if (closingPairChars.test(punctuation)) {
      nodes.push({
        type: "strong",
        children: [{ type: "text", value: `${content}${punctuation}` }],
      });
    } else {
      nodes.push({
        type: "strong",
        children: [{ type: "text", value: content }],
      });
      nodes.push({ type: "text", value: punctuation });
    }
    cursor = index + source.length;
  }

  if (cursor === 0) return [{ type: "text", value }];
  if (cursor < value.length) nodes.push({ type: "text", value: value.slice(cursor) });
  return nodes;
}
