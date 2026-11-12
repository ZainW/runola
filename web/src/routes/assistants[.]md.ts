import { createFileRoute } from '@tanstack/react-router'
import { markdown } from '../assistants'

// /assistants as plain Markdown, for pasting into an assistant or reading anywhere else.
export const Route = createFileRoute('/assistants.md')({
  server: {
    handlers: {
      GET: () =>
        new Response(markdown(), {
          headers: { 'content-type': 'text/markdown; charset=utf-8', 'cache-control': 'public, max-age=300' },
        }),
    },
  },
})
