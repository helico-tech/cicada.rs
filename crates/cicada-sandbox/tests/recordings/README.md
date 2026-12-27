# Recorded Claude Code streams

The `stream-json` output of two real runs and of one with a made-up LLM, played in place of `claude` by the tests of
the `ClaudeCode` harness and of the runner.

- Claude Code 2.1.346, model `claude-haiku-5-5` (`--model haiku`), recorded on 2026-12-12.
- Each run in an empty folder holding one file, `notes.txt`: `The deploy window is Tuesday at 14:00.`
- The prompt on stdin: `Read the file notes.txt and answer in one short sentence: when is the deploy window?`
- The command:

  ```sh
  claude -p --output-format stream-json --verbose --include-partial-messages --model haiku \
    --setting-sources project --strict-mcp-config --mcp-config '{"mcpServers":{}}'
  ```

  with the `CLAUDE*` variables of a surrounding Claude Code session unset, so that no hook, plugin, MCP server or
  setting of the recording machine runs.
- `read-a-file.jsonl`: that command; it reads the file and answers, and exits 0 with the result `success`.
- `max-turns.jsonl`: the same with `--max-turns 1`; it stops after the file was read, and exits 1 with the result
  `error_max_turns`.

## Cuts

- The `system`/`init` line keeps only `type`, `subtype`, `session_id` and `model`, the fields the parser reads.
- Every path of the run's folder became `/work`. The `input_json_delta` pieces of the tool input split the path, so
  the pieces after the first empty one became one piece.
- The `rate_limit_info` of the `rate_limit_event` line became `{"status":"allowed"}`, and the `result` line lost
  `credential_expires_at`: both described the recording account.
- Each `request_id` became a made-up one, `req_` and a counter (`req_000000000000000000000001`), so no id of a real
  API request is kept; the parser does not read it.
- Each line was written again as compact JSON with its keys in their order.

## Thoughts

`thoughts.jsonl` is the stream of a run with thoughts, and `thoughts-session.jsonl` the session that Claude Code wrote
of it. No real LLM was asked: Claude Code 2.1.346, in the `claude-code` image of `images/agent/Dockerfile` without a
network, talked to a small server in its container, on 2026-12-27.

- The same prompt and file, with `--model claude-opus-5-5`, `--permission-mode bypassPermissions` and
  `--setting-sources user`.
- The server answered twice: a thinking block, a redacted one and a call of `Read`; then the same two blocks and the
  answer. Their text, `made-up-signature` and `made-up-redacted-data` are made up.
- The `system`/`init` line is cut as above. The session keeps its `user`, `assistant`, `queue-operation` and
  `last-prompt` lines. The others hold Claude Code's own prompts and tools, and the lines after them name the line
  before them as their parent.

`compacted-session.jsonl` is a session that Claude Code compacted by itself, made and cut in the same way. The server
asked five times for a command that prints a line, and said at the third that 600,000 tokens were used. Claude Code then
asked for a summary, and preserved the third call. The session keeps its `system` line too, the compaction's
`compact_boundary`.
