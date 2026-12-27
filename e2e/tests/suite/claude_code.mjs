// The pinned Claude Code before a made-up LLM, in the `claude-code` image and without a network: the program of the
// step `the_pinned_claude_code_asks_for_the_models_of_its_run`. It is a command run's program, so the image's own
// runner and door are run by hand here, on the loopback of the container. The LLM's first answer calls one subagent for
// each model name and for each built-in type; its other answers end the turn. For the prompt `LONG` it calls a command
// three times instead, and then says that the context is nearly full, so that Claude Code compacts it. Each answer but
// a summary has a thought. The program writes what it saw to /out/report.json, and no thought.
import { spawn } from "node:child_process";
import { cpSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import http from "node:http";
import { join } from "node:path";

const OPUS = "claude-opus-5-5";
const HAIKU = "claude-haiku-5-5";
/** A model whose context of a million tokens Claude Code asks for with a beta, when a short name points at it. */
const OLDER = "claude-opus-4-6";
const LONG_CONTEXT = "context-1m-2025-08-07";
const LONG = "Do much.";
/** Those that the pinned Claude Code sends, as in the example of docs/guide/agents.md. */
const BETAS = [
  "claude-code-20250219", "interleaved-thinking-2025-05-14", "context-management-2025-06-27",
  "per-turn-control-2026-07-01", "mid-conversation-tool-changes-2026-07-01", "thinking-token-count-2026-05-13",
  "effort-2025-11-24", "thinking-display-updates-2026-08-18", "advanced-tool-use-2025-11-20",
  "fallback-credit-2026-06-01",
];
const UPSTREAM = 9000;
const DOOR = 8080;
const THOUGHTS = ["A thought of the made-up model", "a-made-up-signature", "some-made-up-redacted-data"];
const ANSWER = "The made-up answer.";
const SUBAGENTS = [
  {},
  { model: "opus" },
  { model: "sonnet" },
  { model: "haiku" },
  { model: "fable" },
  { subagent_type: "Explore" },
  { subagent_type: "Plan" },
];

/** What Claude Code asked the LLM since the last `asked()`: the body and the `betas` of each message request. */
let requests = [];
let messages = 0;

const thinking = [
  { start: { type: "thinking", thinking: "", signature: "" }, deltas: [
    { type: "thinking_delta", thinking: THOUGHTS[0] }, { type: "signature_delta", signature: THOUGHTS[1] },
  ] },
  { start: { type: "redacted_thinking", data: THOUGHTS[2] }, deltas: [] },
];

/** The calls of the answer to `body`: a name and an input each. */
function callsFor(body) {
  const text = JSON.stringify(body.messages);
  if (text.includes(LONG)) {
    const done = [1, 2, 3].filter(part => text.includes(`output of part ${part}`)).length;
    return done === 3 ? [] : [["Bash", { command: `echo "output of part" ${done + 1}`, description: "do a part" }]];
  }
  const first = !body.messages.some(({ role }) => role === "assistant");
  // Only the main agent has the tool, and it calls it once, before any answer.
  if (!first || isSubagent(body) || !body.tools?.some(({ name }) => name === "Agent")) return [];
  const part = { description: "a part", prompt: "Do the part.", run_in_background: false };
  return SUBAGENTS.map(input => ["Agent", { ...part, ...input }]);
}

const isSummary = body => /create a detailed summary/i.test(JSON.stringify(body.messages.at(-1)));

/** The SSE answer to `body`. */
function answer(body) {
  const summary = isSummary(body);
  const calls = summary ? [] : callsFor(body);
  const text = summary ? "<summary>The made-up summary.</summary>" : ANSWER;
  const said = calls.length > 0
    ? calls.map(([name, input], index) => ({
        start: { type: "tool_use", id: `toolu_${messages}_${index}`, name, input: {} },
        deltas: [{ type: "input_json_delta", partial_json: JSON.stringify(input) }],
      }))
    : [{ start: { type: "text", text: "" }, deltas: [{ type: "text_delta", text }] }];
  // The third call of a long run comes with a context that is nearly full.
  const full = calls[0]?.[1].command?.endsWith("3");
  const message = {
    id: `msg_${++messages}`, type: "message", role: "assistant", model: body.model, content: [], stop_reason: null,
    stop_sequence: null, usage: { input_tokens: full ? 600_000 : 10, output_tokens: 1 },
  };
  const events = [{ type: "message_start", message }];
  for (const [index, { start, deltas }] of [...(summary ? [] : thinking), ...said].entries()) {
    events.push({ type: "content_block_start", index, content_block: start });
    events.push(...deltas.map(delta => ({ type: "content_block_delta", index, delta })));
    events.push({ type: "content_block_stop", index });
  }
  const stop_reason = calls.length > 0 ? "tool_use" : "end_turn";
  events.push({ type: "message_delta", delta: { stop_reason, stop_sequence: null }, usage: { output_tokens: 20 } });
  events.push({ type: "message_stop" });
  return events.map(event => `event: ${event.type}\ndata: ${JSON.stringify(event)}\n\n`).join("");
}

const isSubagent = body => JSON.stringify(body.messages[0]).includes("Do the part.");

const llm = http.createServer(async (request, response) => {
  let text = "";
  for await (const chunk of request) text += chunk;
  if (!request.url.startsWith("/v1/messages") || request.url.startsWith("/v1/messages/count_tokens")) {
    response.writeHead(404, { "content-type": "application/json" });
    return response.end('{"type":"error","error":{"type":"not_found_error","message":"not here"}}');
  }
  const body = JSON.parse(text);
  requests.push({ ...body, betas: request.headers["anthropic-beta"]?.split(",") ?? [] });
  response.writeHead(200, { "content-type": "text/event-stream" });
  response.end(answer(body));
});
await new Promise(ready => llm.listen(UPSTREAM, "127.0.0.1", ready));

/** The requests since the last call, with the models that the main agent and the subagents asked for and the betas that
 * are not of `BETAS`, each once, sorted. */
function asked() {
  const seen = requests;
  requests = [];
  const models = of => [...new Set(seen.filter(of).map(({ model }) => model))].sort();
  const betas = [...new Set(seen.flatMap(body => body.betas).filter(beta => !BETAS.includes(beta)))];
  return { bodies: seen, main: models(body => !isSubagent(body)), subagents: models(isSubagent), betas };
}

/** Runs a program to its end: its exit code and what it printed. */
function run(program, args, { env = {}, input = "", cwd = "/work" } = {}) {
  const child = spawn(program, args, { cwd, env: { ...process.env, ...env } });
  let output = "";
  child.stdout.on("data", chunk => (output += chunk));
  child.stderr.on("data", chunk => (output += chunk));
  child.stdin.on("error", () => {});
  child.stdin.end(input);
  return new Promise((done, failed) => {
    child.on("error", failed);
    child.on("close", code => done({ code, output }));
  });
}

/** Runs `claude` by itself, as the runner starts it but with its own model names. */
function claude(url, folder, args = []) {
  return run(
    "claude",
    ["-p", "--output-format", "stream-json", "--verbose", "--permission-mode", "bypassPermissions", "--model", OPUS,
      "--setting-sources", "user", "--strict-mcp-config", "--mcp-config", '{"mcpServers":{}}', ...args],
    {
      input: "Do it.",
      env: {
        ANTHROPIC_BASE_URL: url, ANTHROPIC_API_KEY: "run-token", CLAUDE_CONFIG_DIR: folder,
        CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
      },
    },
  );
}

/** Runs `use` with the image's door before the LLM, letting `models` and `betas` through: its last `usage.json`. */
async function withDoor(name, models, use, betas = BETAS) {
  const folder = `/tmp/${name}-door`;
  mkdirSync(folder);
  const price = {
    input: 1, output: 1, cacheWrite5m: 1, cacheWrite1h: 1, cacheRead: 1, serverToolRequest: 1, contextTokens: 1_000_000,
  };
  writeFileSync(join(folder, "key"), "made-up-key");
  writeFileSync(join(folder, "door.json"), JSON.stringify({
    format: 1, token: "run-token", upstream: `http://127.0.0.1:${UPSTREAM}`, keyFile: "key", budget: 1000,
    prices: Object.fromEntries(models.map(model => [model, price])), betas,
  }));
  const args = ["door", "--in", folder, "--out", folder, "--listen", `127.0.0.1:${DOOR}`];
  const door = spawn("cicada-sandbox", args, { stdio: "inherit" });
  const ended = new Promise(done => door.on("close", done));
  try {
    while (!(await fetch(`http://127.0.0.1:${DOOR}/ready`).catch(() => null))?.ok) {
      if (door.exitCode !== null) throw new Error(`the door exited with ${door.exitCode}`);
      await new Promise(done => setTimeout(done, 100));
    }
    await use();
  } finally {
    door.kill("SIGTERM");
    await ended;
  }
  return JSON.parse(readFileSync(join(folder, "usage.json")));
}

/** Runs the image's runner behind its door on a run of `model` that names `models` too and keeps no thoughts. */
async function runner(name, { model = OPUS, models = [], prompt = "Do it.", betas = BETAS } = {}) {
  const at = part => `/tmp/${name}-${part}`;
  for (const part of ["in", "out", "work"]) mkdirSync(at(part));
  writeFileSync(join(at("in"), "run.json"), JSON.stringify({
    format: 1, harness: { kind: "claudeCode", model, models }, prompt, keepThoughts: false,
    door: { url: `http://127.0.0.1:${DOOR}`, token: "run-token" },
  }));
  let ran;
  const usage = await withDoor(name, [model, ...models], async () => {
    ran = await run("cicada-sandbox", ["run", "--in", at("in"), "--out", at("out"), "--work", at("work")]);
  }, betas);
  return { ...ran, usage, out: at("out"), end: JSON.parse(readFileSync(join(at("out"), "end.json"))) };
}

/** Whether a thought, or a block of one, is anywhere in `text`. */
const thinks = text => THOUGHTS.some(thought => text.includes(thought)) || /"type":"(redacted_)?thinking"/.test(text);

/** The text of every file below `folder`. */
const textOf = folder =>
  readdirSync(folder, { recursive: true, withFileTypes: true })
    .filter(entry => entry.isFile())
    .map(entry => readFileSync(join(entry.parentPath, entry.name), "utf8"))
    .join("\n");

/** What a check says of the models, the betas and the counts of a run. */
const seen = ({ main, subagents, betas }, { refusals, complete }) => ({ main, subagents, betas, refusals, complete });

/** Goes on from the session of the runner's `ran` in a new config folder: what the last request sent of it. */
async function goesOn(name, ran) {
  const folder = `/tmp/${name}-next`;
  const file = `${ran.end.session}.jsonl`;
  mkdirSync(join(folder, "projects/-work"), { recursive: true });
  cpSync(join(ran.out, "session", file), join(folder, "projects/-work", file));
  asked();
  const next = await claude(`http://127.0.0.1:${UPSTREAM}`, folder, ["--resume", ran.end.session]);
  if (next.code !== 0) console.log(next.output);
  const sent = asked().bodies.at(-1)?.messages ?? [];
  const text = JSON.stringify(sent);
  const blocks = sent.flatMap(({ content }) => (Array.isArray(content) ? content : []));
  const count = kind => blocks.filter(({ type }) => type === kind).length;
  return {
    code: next.code, thinks: thinks(text), calls: count("tool_use"), results: count("tool_result"),
    answered: text.includes(ANSWER), text,
  };
}

const report = {};

// What Claude Code asks for by itself.
const alone = await claude(`http://127.0.0.1:${UPSTREAM}`, "/tmp/alone");
const { main, subagents, betas } = asked();
report.byItself = { code: alone.code, main, subagents, betas, thinks: thinks(alone.output) };

// The same behind a door that lets opus through alone: what the other names ask for is refused.
const refused = await withDoor("refused", [OPUS], () => claude(`http://127.0.0.1:${DOOR}`, "/tmp/refused"));
report.refused = seen(asked(), refused);

// A run that names opus, and one that names haiku too.
const one = await runner("one");
report.oneModel = { outcome: one.end.outcome, ...seen(asked(), one.usage) };
const two = await runner("two", { models: [HAIKU] });
report.twoModels = { outcome: two.end.outcome, ...seen(asked(), two.usage) };

// A model that needs one beta more: its subagents are refused without it.
const without = await runner("without", { model: OLDER });
report.withoutBeta = { outcome: without.end.outcome, ...seen(asked(), without.usage) };
const older = await runner("older", { model: OLDER, betas: [...BETAS, LONG_CONTEXT] });
report.withBeta = { outcome: older.end.outcome, ...seen(asked(), older.usage) };

// No thought is left of the run, and Claude Code goes on from its session.
report.kept = { log: thinks(one.output), out: thinks(textOf(one.out)) };
const { text: _, ...next } = await goesOn("one", one);
report.goesOn = next;

// The same for a run that Claude Code compacted, whose session goes on with the summary and the turn that it preserved.
const long = await runner("long", { prompt: LONG });
const summaries = asked().bodies.filter(isSummary).length;
const { text, ...after } = await goesOn("long", long);
report.compacted = {
  outcome: long.end.outcome, summaries, kept: thinks(long.output + textOf(long.out)), ...after,
  summary: text.includes("The made-up summary."),
  parts: [1, 2, 3].filter(part => text.includes(`output of part ${part}`)),
};
if (alone.code !== 0) console.log(alone.output);

writeFileSync("/out/report.json", JSON.stringify(report));
llm.close();
llm.closeAllConnections();
