// An overview of a node, with a token that only reads: its flow runs with their counts, the failures that nobody
// handled yet, its workers, and the log of the container that started last.
import { Cicada } from "@helico-tech/cicada";

const server = process.env["CICADA_SERVER"] ?? "http://127.0.0.1:8080";
const cicada = new Cicada(server, { token: process.env["CICADA_TOKEN"] });

/**
 * Prints one line. A key, an error and a line of a log are text that others wrote, and such text can hold characters
 * that drive a terminal: so every control, format and line-breaking character but the tab is shown as its code.
 */
function print(...cells: unknown[]): void {
  const line = cells.map(cell => cell ?? "-").join("  ");
  console.log(line.replace(/(?!\t)[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, char => `\\u{${char.codePointAt(0)?.toString(16)}}`));
}

function heading(text: string): void {
  console.log();
  print(text);
}

async function overview(): Promise<void> {
  // First what answers, and what it has. A list needs its route and the projection that fills it, and another host than
  // `cicada-server` may have one without the other.
  const node = await cicada.node();
  const has = (route: string, list: string) => node.operations.includes(route) && node.projections.includes(list);
  print(`${node.id} runs ${node.appVersion ?? "an app without a version"} on Cicada ${node.cicadaVersion}`);

  if (has("listFlowRuns", "cicada.flow-runs")) {
    const { total, types, complete } = await cicada.flows.stats();
    heading(`FLOW RUNS: ${total.running} running, ${total.failed} failed${complete ? "" : " (still counting)"}`);
    for (const { type, counts } of types) {
      print(type, `${counts.running} running, ${counts.failed} failed, ${counts.done} done`);
    }
    // One page of the newest runs. A loop over the listing itself would read them all.
    for (const run of (await cicada.flows.list({ limit: 10 }).page()).items) {
      print(run.startedAt, run.stuck ? "stuck" : run.status, run.run, run.stuck?.error ?? run.failure);
    }
  }

  const { openFailed } = await cicada.stats();
  heading(`OPEN FAILURES: ${openFailed}`);
  const failures = cicada.outcomes({ status: "failed", handled: false, order: "desc", limit: 10 });
  for (const failure of (await failures.page()).items) {
    print(failure.finishedAt, failure.actor, failure.message.type, failure.error?.split("\n", 1)[0]);
  }

  const workers = await cicada.workers.list();
  heading(`WORKERS: ${workers.length}`);
  for (const { id, status, runningTurns, about } of workers) {
    print(id, status, `${runningTurns} of ${about?.concurrency ?? "?"} turns`, about?.hostname, about?.runtime);
  }

  if (has("listContainers", "cicada.container-jobs")) {
    const [job] = (await cicada.containers.list({ status: "running", limit: 1 }).page()).items;
    if (!job) return heading("NO CONTAINER RUNS");
    // Where this node reads the log: `container` or `store`. With `none` the container is out of its reach.
    const source = (await cicada.containers.get(job.address))?.log.source;
    heading(`LOG OF ${job.address}, from ${source}`);
    for await (const line of cicada.containers.followLog(job.address, { tail: 20 })) print(line.text);
    print(`ended: ${(await cicada.containers.get(job.address))?.status ?? "removed"}`);
  }
}

try {
  await overview();
} catch (error) {
  // Node itself would print the error as it is, and its text can quote what others wrote.
  print(error);
  process.exitCode = 1;
}
