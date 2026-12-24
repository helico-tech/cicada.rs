#!/usr/bin/env node
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { parseArgs } from "node:util";
import { Cicada } from "./client.ts";
import { type Contract, contractOf, generate } from "./gen.ts";
import { parseJson } from "./json.ts";
import { isObject } from "./schema.ts";

const USAGE = `Writes TypeScript types for the actors of a node.

Usage: cicada-ts gen --server <URL> --out <FILE>
       cicada-ts gen --contracts <DIR> --out <FILE>

  --server <URL>     Take the types that this node knows. CICADA_TOKEN is sent as its token
  --contracts <DIR>  Take the contracts in the .json files of this folder
  --out <FILE>       The file to write, such as src/cicada.gen.ts
  -h, --help         Print this
`;

/** The command line is wrong. */
class UsageError extends Error {}

async function main(): Promise<void> {
  const { command, help, server, contracts: folder, out } = readArguments();
  if (help) {
    process.stdout.write(USAGE);
    return;
  }
  if (command !== "gen") throw new UsageError("the command is `gen`");
  if ((server === undefined) === (folder === undefined)) throw new UsageError("give either --server or --contracts");
  if (!out) throw new UsageError("give the file to write with --out");
  const contracts = server === undefined ? fromFolder(folder ?? "") : await fromServer(server);
  if (contracts.length === 0) throw new Error(`no contracts in ${server ?? folder}`);
  const text = generate(contracts);
  mkdirSync(dirname(out), { recursive: true });
  writeFileSync(out, text);
  console.log(`Wrote the types of ${contracts.length} actor type${contracts.length === 1 ? "" : "s"} to ${out}`);
}

function readArguments() {
  try {
    const { values, positionals } = parseArgs({
      allowPositionals: true,
      options: {
        server: { type: "string" },
        contracts: { type: "string" },
        out: { type: "string" },
        help: { type: "boolean", short: "h" },
      },
    });
    return { ...values, command: positionals.join(" ") };
  } catch (error) {
    throw new UsageError((error as Error).message);
  }
}

async function fromServer(url: string): Promise<Contract[]> {
  const types = await new Cicada(url, { token: process.env.CICADA_TOKEN }).types();
  if (!Array.isArray(types)) throw new Error(`${url} answered no list of types`);
  return types.map(({ name, state, messages }) => contractOf({ type: name, state, messages }));
}

function fromFolder(folder: string): Contract[] {
  const contracts: Contract[] = [];
  for (const file of readdirSync(folder).filter(name => name.endsWith(".json"))) {
    const path = join(folder, file);
    try {
      const value = parseJson(readFileSync(path, "utf8"));
      // The snapshot of a projection, which a host may keep beside its contracts.
      if (isObject(value) && "row" in value && !("type" in value)) continue;
      contracts.push(contractOf(value));
    } catch (error) {
      throw new Error(`${path}: ${(error as Error).message}`, { cause: error });
    }
  }
  return contracts;
}

try {
  await main();
} catch (error) {
  const usage = error instanceof UsageError;
  console.error(`cicada-ts: ${(error as Error).message}${usage ? `\n\n${USAGE}` : ""}`);
  process.exitCode = usage ? 2 : 1;
}
