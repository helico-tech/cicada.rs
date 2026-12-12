# Recorded Claude Code streams

The `stream-json` output of two real runs, played by the `ClaudeCode` harness tests in place of `claude`.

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
