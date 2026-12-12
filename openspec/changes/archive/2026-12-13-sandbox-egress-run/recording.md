# The pinned Claude Code behind the door's proxy

Recorded on 2026-12-13 for design decision 6. Claude Code 2.1.346 (`claude --version`) in the agent image
(`images/agent/Dockerfile`, target `claude-code`), on an internal Docker network, so no request left the machine and
no real key was used. The raw records hold Claude Code's own system prompt and are not kept here.

## Method

One small Node server on the network alias `door`, port 8080, stood for the door in both its parts: it logged each
request's method, request target (origin form `/…` or absolute form `http://…`), `Host`, whether a
`Proxy-Authorization` came with it and whether it held `run:<token>`, and, for the Messages API, the first 300
characters of each tool result. It answered the first `POST /v1/messages` with a stream that calls WebFetch on
`https://example.test/page` and the second with the text `done`; every `CONNECT` it refused with `403`.

`claude -p "Fetch https://example.test/page" --output-format stream-json --verbose --setting-sources user
--permission-mode bypassPermissions` ran in the image with `CLAUDE_CONFIG_DIR` holding the runner's `settings.json`
(nonessential traffic off, `bypassPermissions`), `ANTHROPIC_BASE_URL=http://door:8080`, `ANTHROPIC_API_KEY` the run
token, and `HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY` and `http_proxy` all `http://run:<token>@door:8080`. Three runs:

| Run | `NO_PROXY` and `no_proxy` | `skipWebFetchPreflight` in `settings.json` |
| --- | --- | --- |
| A | `localhost,door` (an image's value, then the door's host) | `true` |
| B | `localhost,door` | absent |
| C | unset | `true` |

Each run exited 0 with the result `done`.

## Seen

- **A.** Both Messages API calls arrived as `POST /v1/messages?beta=true` in origin form, `Host: door:8080`, without
  `Proxy-Authorization`, with the run token as `x-api-key`. WebFetch went through the proxy as
  `CONNECT example.test:443` with `Proxy-Authorization` holding `run:<token>`; no call to `api.anthropic.com`. The
  tool result was `proxy refused the connection`.
- **B.** The Messages API calls as in A. WebFetch's preflight went through the proxy as `CONNECT api.anthropic.com:443`,
  and no tunnel to `example.test` was asked for. The tool result was `Unable to verify if domain example.test is safe
  to fetch. This may be due to network restrictions or enterprise security policies blocking claude.ai.`
- **C.** Without `NO_PROXY`, the Messages API calls went to the proxy in absolute form,
  `POST http://door:8080/v1/messages?beta=true` with `Proxy-Authorization`, which the door refuses. WebFetch as in A.

## Against the design

1. With the four proxy variables set and `NO_PROXY` holding the door's host after an image's own value, Claude Code's
   calls to `ANTHROPIC_BASE_URL` reach the door in origin form, straight: decision 3 holds, and run C shows that
   `NO_PROXY` is needed.
2. Claude Code reads `skipWebFetchPreflight` from the run's `settings.json`: with it, WebFetch asks the proxy for the
   page's host alone; without it, for `api.anthropic.com` first, and refuses the page without an answer. Decision 4
   holds.
3. Claude Code honours the proxy's credentials in the URL: the tunnel carries `Proxy-Authorization` with
   `run:<token>`.

To record again after a Claude Code bump, repeat these three runs against the new image.
