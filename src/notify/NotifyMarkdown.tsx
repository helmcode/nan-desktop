// Renders a notification item's `body_md` (design.md §8). Three layers, each
// enough on its own: skipHtml drops raw HTML from the markdown tree,
// rehype-sanitize keeps only the allowlisted tags with no attributes, and
// allowedElements + unwrapDisallowed turn any other node (links, images,
// headings, blockquotes, code blocks) into its text. No remark-gfm: bare
// URLs and tables stay plain text. The allowlist is shared with the server.

import Markdown, { type Options } from "react-markdown";
import rehypeSanitize, { defaultSchema } from "rehype-sanitize";

export const NOTIFY_MARKDOWN_ALLOWED_ELEMENTS = ["p", "br", "em", "strong", "code", "ul", "ol", "li"];

const SCHEMA = {
  ...defaultSchema,
  tagNames: [...NOTIFY_MARKDOWN_ALLOWED_ELEMENTS],
  attributes: {},
  protocols: {},
  required: {},
  clobber: [],
};

const REHYPE_PLUGINS: Options["rehypePlugins"] = [[rehypeSanitize, SCHEMA]];

export function NotifyMarkdown({ source }: { source: string }) {
  return (
    <div className="notify-md">
      <Markdown
        skipHtml
        allowedElements={NOTIFY_MARKDOWN_ALLOWED_ELEMENTS}
        unwrapDisallowed
        rehypePlugins={REHYPE_PLUGINS}
      >
        {source}
      </Markdown>
    </div>
  );
}
