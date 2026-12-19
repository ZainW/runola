// What /assistants says about each assistant, kept in one place so the page and /assistants.md
// never disagree.

import { SITE_URL } from './site'

export type Os = 'mac' | 'linux'
export const OSES: Os[] = ['mac', 'linux']
export const OS_NAME: Record<Os, string> = { mac: 'Mac', linux: 'Linux' }
/** "On a Mac", "On Linux". */
export const ON_OS: Record<Os, string> = { mac: 'On a Mac', linux: 'On Linux' }

/** Where Runola lives once installed. "you" stands for your user name. */
export const FULL_PATH: Record<Os, string> = {
  mac: '/Users/you/Applications/Runola.app/Contents/MacOS/Runola',
  linux: '/home/you/.local/bin/runola',
}

/** Connects every assistant found on the computer, after showing what it will change. */
export const CONNECT = 'runola assistants connect'

export type Snippet = {
  /** What to do with it: run it, or add it to a file. */
  kind: 'run' | 'file'
  /** The file it goes in, for `file`. */
  file?: string
  text: string
}

export type Assistant = {
  key: string
  name: string
  /** Its own documentation on adding MCP servers. */
  docs: string
  /** Opened from the Dock or a launcher, so it doesn't see the PATH your terminal does. */
  app: boolean
  /** Where its settings live, per computer. */
  settings: Record<Os, string>
  /** How to add Runola by hand, per computer. */
  steps: (os: Os) => Snippet[]
  /** A line after the steps. */
  after?: string
}

const json = (value: unknown) => JSON.stringify(value, null, 2)

export const ASSISTANTS: Assistant[] = [
  {
    key: 'claude-code',
    name: 'Claude Code',
    docs: 'https://code.claude.com/docs/en/mcp',
    app: false,
    settings: { mac: '~/.claude.json', linux: '~/.claude.json' },
    steps: () => [{ kind: 'run', text: 'claude mcp add --scope user runola -- runola mcp' }],
    after: 'Then type /mcp in Claude Code: runola is in the list.',
  },
  {
    key: 'codex',
    name: 'Codex',
    docs: 'https://developers.openai.com/codex/mcp',
    app: false,
    settings: { mac: '~/.codex/config.toml', linux: '~/.codex/config.toml' },
    steps: () => [
      { kind: 'run', text: 'codex mcp add runola -- runola mcp' },
      { kind: 'file', file: '~/.codex/config.toml', text: '[mcp_servers.runola]\ncommand = "runola"\nargs = ["mcp"]' },
    ],
  },
  {
    key: 'cursor',
    name: 'Cursor',
    docs: 'https://cursor.com/docs/mcp',
    app: true,
    settings: { mac: '~/.cursor/mcp.json', linux: '~/.cursor/mcp.json' },
    steps: (os) => [
      { kind: 'file', file: '~/.cursor/mcp.json', text: json({ mcpServers: { runola: { command: FULL_PATH[os], args: ['mcp'] } } }) },
    ],
  },
  {
    key: 'vscode',
    name: 'VS Code',
    docs: 'https://code.visualstudio.com/docs/copilot/customization/mcp-servers',
    app: true,
    settings: {
      mac: '~/Library/Application Support/Code/User/mcp.json',
      linux: '~/.config/Code/User/mcp.json',
    },
    steps: (os) => [
      {
        kind: 'run',
        text: `code --add-mcp '${JSON.stringify({ name: 'runola', command: FULL_PATH[os], args: ['mcp'] })}'`,
      },
    ],
  },
  {
    key: 'opencode',
    name: 'OpenCode',
    docs: 'https://opencode.ai/docs/mcp-servers/',
    app: false,
    settings: { mac: '~/.config/opencode/opencode.json', linux: '~/.config/opencode/opencode.json' },
    steps: () => [
      {
        kind: 'file',
        file: '~/.config/opencode/opencode.json',
        text: json({ mcp: { runola: { type: 'local', command: ['runola', 'mcp'], enabled: true } } }),
      },
    ],
  },
  {
    key: 'claude-desktop',
    name: 'Claude Desktop',
    docs: 'https://modelcontextprotocol.io/docs/develop/connect-local-servers',
    app: true,
    settings: {
      mac: '~/Library/Application Support/Claude/claude_desktop_config.json',
      linux: '~/.config/Claude/claude_desktop_config.json',
    },
    steps: (os) => [
      {
        kind: 'file',
        file:
          os === 'mac'
            ? '~/Library/Application Support/Claude/claude_desktop_config.json'
            : '~/.config/Claude/claude_desktop_config.json',
        text: json({ mcpServers: { runola: { command: FULL_PATH[os], args: ['mcp'] } } }),
      },
    ],
  },
]

export const DEFAULT_ASSISTANT = 'claude-code'

export function assistant(key: string | undefined): Assistant {
  const found = ASSISTANTS.find((a) => a.key === (key ?? DEFAULT_ASSISTANT))
  if (!found) throw new Error(`no assistant ${key}`)
  return found
}

/** What an assistant may be allowed to do, and whether it can when first connected. */
export const LEVELS: { name: string; lets: string; first: boolean }[] = [
  {
    name: 'read',
    lets: 'Read meetings: your notes, the finished notes, transcripts and action items, including what’s done (list_action_items)',
    first: true,
  },
  { name: 'edit', lets: 'Name speakers and retitle meetings', first: false },
  { name: 'write_up', lets: 'Transcribe meetings and write their notes, with the services in your settings', first: false },
  { name: 'record', lets: 'Start and stop recordings, which Runola always shows', first: false },
]

/** The tool that is always offered, even before assistants are turned on. */
export const STATUS_TOOL = 'runola_status'

/** The tools each level adds, as the MCP server lists them. */
export const TOOLS: { level: string; names: string[] }[] = [
  { level: 'read', names: ['list_meetings', 'list_action_items', 'search_meetings', 'read_meeting', 'read_transcript'] },
  { level: 'edit', names: ['rename_speaker', 'retitle_meeting'] },
  { level: 'write_up', names: ['write_up_meeting', 'rewrite_notes'] },
  { level: 'record', names: ['recording_status', 'start_recording', 'stop_recording'] },
]

export const NEVER = 'An assistant can never delete meetings, hear the audio, see where files are or read your keys.'

export const ASK = 'What did we decide about pricing in yesterday’s sync?'
export const CATCH_UP = '/mcp__runola__catch-up'

/** The page as Markdown, for /assistants.md and the copy button. Every assistant, both computers. */
export function markdown(): string {
  const fence = (s: Snippet) => {
    const lang = s.kind === 'run' ? 'sh' : s.file?.endsWith('.toml') ? 'toml' : 'json'
    return '```' + lang + '\n' + s.text + '\n```'
  }
  const describe = (s: Snippet) => (s.kind === 'run' ? 'Run:' : `Add this to \`${s.file}\`, beside anything already there:`)
  const out: string[] = [
    '# Runola in your assistant',
    '',
    `Claude Code, Codex, Cursor and other assistants can read your Runola meetings when you ask them: what was decided, who owns what, what someone said. Runola's MCP server runs on your computer, and nothing goes through a server. It needs the latest Runola. Web page: ${SITE_URL}/assistants`,
    '',
    '## 1. Install Runola',
    '',
    `Download it from ${SITE_URL}/download. On Linux the installer puts \`runola\` on your PATH. On a Mac, open Runola's Settings, then Command line, then Install.`,
    '',
    '## 2. Connect your assistant',
    '',
    'The quick way, for every assistant on your computer at once. It shows exactly what it will change and asks first:',
    '',
    '```sh\n' + CONNECT + '\n```',
    '',
    'Or by hand, below. Apps opened from the Dock or a launcher (Cursor, VS Code, Claude Desktop) don’t see the PATH your terminal does, so they get Runola’s full path; replace "you" with your user name.',
    '',
  ]
  for (const a of ASSISTANTS) {
    out.push(`### ${a.name}`, '', `Its MCP documentation: ${a.docs}`, '')
    const perOs = a.app || OSES.some((os) => a.settings[os] !== a.settings.mac)
    for (const os of perOs ? OSES : (['mac'] as Os[])) {
      if (perOs) out.push(`${ON_OS[os]}:`, '')
      for (const s of a.steps(os)) out.push(describe(s), '', fence(s), '')
    }
    if (a.after) out.push(a.after, '')
  }
  out.push(
    '## 3. Turn assistants on',
    '',
    `\`${CONNECT}\` turns them on. By hand, it's Runola's Settings, then Assistants, or:`,
    '',
    '```sh\nrunola assistants on\n```',
    '',
    '## 4. Ask',
    '',
    `Restart the assistant, then ask about a meeting, for example "${ASK}" In Claude Code, Runola's prompts are slash commands, such as \`${CATCH_UP}\`.`,
    '',
    '## What it may do',
    '',
    'You decide, in Runola. An assistant can’t change it.',
    '',
    '| Level | Lets it | When first connected |',
    '| --- | --- | --- |',
    ...LEVELS.map((l) => `| \`${l.name}\` | ${l.lets} | ${l.first ? 'Allowed' : 'Not until you allow it'} |`),
    '',
    `\`${STATUS_TOOL}\` is always available. The tools each level adds:`,
    '',
    ...TOOLS.map((t) => `- \`${t.level}\`: ${t.names.map((name) => `\`${name}\``).join(', ')}`),
    '',
    NEVER,
    '',
    '```sh\nrunola assistants access read,edit\n```',
    '',
    '## If it doesn’t show up',
    '',
    '- **It can’t find runola.** An app opened from the Dock or a launcher doesn’t see your terminal’s PATH. Use the full path, which `runola assistants connect` does for you.',
    '- **It says Runola is turned off.** Assistants are connected but not allowed in: run `runola assistants on`.',
    '- **Runola’s tools aren’t listed.** Restart the assistant after connecting it.',
    '- **Check everything** with `runola doctor`. It says what works and the command that fixes what doesn’t.',
    '',
  )
  return out.join('\n')
}
