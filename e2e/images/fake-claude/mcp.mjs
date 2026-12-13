// The fake `claude`'s MCP client: it reads Claude Code's MCP config of the run (argv[2]), and asks its server `door`
// as Claude Code would, straight with the config's headers: `initialize`, `tools/list`, then `tools/call` of each tool
// named in argv[3..]. It prints one JSON object: each answer's method, HTTP status and body.
import { readFileSync } from 'node:fs';

const door = JSON.parse(readFileSync(process.argv[2], 'utf8')).mcpServers.door;
let id = 0;

async function ask(method, params) {
  const response = await fetch(door.url, {
    method: 'POST',
    headers: { ...door.headers, 'content-type': 'application/json', accept: 'application/json, text/event-stream' },
    body: JSON.stringify({ jsonrpc: '2.0', id: ++id, method, params }),
  });
  return { method, status: response.status, body: await response.json() };
}

const client = { name: 'fake-claude', version: '0' };
const answers = [
  await ask('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: client }),
  await ask('tools/list', {}),
];
for (const name of process.argv.slice(3)) {
  answers.push(await ask('tools/call', { name, arguments: { query: 'cicada' } }));
}
console.log(JSON.stringify(answers));
