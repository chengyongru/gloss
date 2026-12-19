import { memo, useMemo } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import remend from "remend";
import { remarkCjkStrongBoundaries } from "../markdown";
import { isTauri } from "../types";

// Module-hoisted plugin array & component map so react-markdown NEVER rebuilds
// its unified pipeline or re-parses historical blocks on unrelated renders.
const REMARK_PLUGINS = [remarkGfm, remarkCjkStrongBoundaries];

// Matches nanobot's `REMEND_OPTIONS = { htmlTags: false }`:
// repairs unclosed **bold**, *italic*, `code`, ~~del~~, and [links](url mid-stream
// so tokens never flash raw markdown markers or reflow/jump when closing delimiters arrive.
const REMEND_OPTIONS = { htmlTags: false } as const;

const MARKDOWN_COMPONENTS: Components = {
  a({ href, children, ...props }) {
    if (!href || href === "streamdown:incomplete-link") {
      return <>{children}</>;
    }
    return (
      <a
        {...props}
        href={href}
        rel="noopener noreferrer"
        onClick={(event) => {
          event.preventDefault();
          if (isTauri) {
            openUrl(href).catch(() => undefined);
          } else {
            window.open(href, "_blank", "noopener,noreferrer");
          }
        }}
      >
        {children}
      </a>
    );
  },
};

const MemoMarkdownBlock = memo(function MemoMarkdownBlock({ content }: { content: string }) {
  return (
    <div className="md-block">
      <ReactMarkdown remarkPlugins={REMARK_PLUGINS} components={MARKDOWN_COMPONENTS}>
        {content}
      </ReactMarkdown>
    </div>
  );
});

/**
 * Splits Markdown into top-level blocks (keeping fenced code blocks and tables
 * intact) in one unified list. Both streaming AND completed renders use the EXACT
 * same block structure (`preserveStreamingLayout` from nanobot's MessageBubble.tsx),
 * so finishing a stream NEVER swaps DOM structure or triggers a layout jump!
 */
function splitMarkdownBlocks(markdown: string): string[] {
  const normalized = markdown.replace(/\r\n/g, "\n");
  if (!normalized.trim()) return [];
  const lines = normalized.split("\n");
  const blocks: string[] = [];
  let current: string[] = [];
  let inFence = false;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (/^\s*(```|~~~)/.test(line)) {
      inFence = !inFence;
    }
    if (!inFence && line.trim() === "" && current.length > 0) {
      blocks.push(current.join("\n"));
      current = [];
    } else {
      current.push(line);
    }
  }
  if (current.length > 0) {
    const tail = current.join("\n");
    if (tail.trim()) {
      blocks.push(tail);
    }
  }
  return blocks;
}

export const MarkdownAnswer = memo(function MarkdownAnswer({
  content,
  streaming = false,
}: {
  content: string;
  streaming?: boolean;
}) {
  const blocks = useMemo(() => {
    const prepared = streaming ? remend(content, REMEND_OPTIONS) : content;
    return splitMarkdownBlocks(prepared);
  }, [content, streaming]);

  return (
    <article className={`markdown-answer${streaming ? " is-streaming" : ""}`}>
      {blocks.map((block, index) => (
        <MemoMarkdownBlock key={index} content={block} />
      ))}
    </article>
  );
});
