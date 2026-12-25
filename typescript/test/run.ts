import { parseExact, parseJson, writeJson } from "../src/json.ts";
import type { FlowState, FlowType } from "../src/flow/index.ts";
import { type CompleteResult, contractHash, type TurnReport, type TurnSource } from "../src/worker/index.ts";
import { answers, type ActorCreate, type TurnLease, type TurnMessage, type TurnSend } from "../src/worker/leases.ts";

const NOW = "2027-01-01T00:00:00Z";

/** The armed turn of a run of `flow` with this journal, as a node leases it. */
export function leaseOf(flow: FlowType<any, any>, epoch = 1, journal: object[] = [], ttl = "PT0.3S"): TurnLease {
  const actor = `${flow.type}/r1`;
  const lease = {
    ...{ actor, epoch, ttl, version: 1, claimedAt: NOW, leaseUntil: NOW },
    state: { ...(flow.initial(null) as object), journal, armed: "m1" },
    message: {
      ...{ id: "m1", type: "Continue", payload: {}, to: actor, from: null, deliverAt: NOW, correlationId: null },
      ...{ headers: {}, seq: 1, attempt: 1, failures: 0, lostClaims: 0, lastError: null, retry: null, causedBy: null },
      ...{ retention: null, notification: false },
    },
  };
  return lease as unknown as TurnLease;
}

/** A source that gives what `next` has for each lease call while no turn has been reported, and takes every report. */
export function fakeNode(next: (epoch: number) => TurnLease | undefined) {
  const reports: TurnReport[] = [];
  const released: unknown[] = [];
  let epoch = 0;
  const completed: CompleteResult = {
    ...{ result: "completed", outcome: { kind: "done" }, cause: null, version: 1, sent: [], cancelled: [] },
  };
  const source: TurnSource = {
    types: async () => ({ types: [], replacesContracts: false }),
    register: async (name, contract) => {
      const hash = await contractHash(writeJson({ type: name, ...contract }));
      return { result: "registered", type: { version: 1, baseVersion: 0, ...contract, name, hash } as never };
    },
    lease: async () => {
      const lease = reports.length ? undefined : next(++epoch);
      return { result: "leased", leases: lease ? [lease] : [] };
    },
    renew: async () => ({ result: "renewed", ttl: "PT0.3S", leaseUntil: NOW, cancelRequested: false }),
    release: async (actor, epoch) => void released.push([actor, epoch]),
    complete: async (_actor, _epoch, _id, report) => {
      reports.push(report);
      return completed;
    },
  };
  return { source, reports, released };
}

/** A run of a flow without a node: its state, its own messages in the order they are due, and what it did outside. */
export class TestRun {
  readonly address: string;
  state: FlowState;
  now: string;
  /** The messages that wait. */
  mailbox: TurnSend[] = [];
  /** What it sent to others, and the actors it created. */
  readonly sent: TurnSend[] = [];
  readonly created: ActorCreate[] = [];
  /** The reasons of the turns that failed. */
  readonly failed: { reason: string; retryable: boolean }[] = [];
  readonly logged: string[] = [];
  stopped = false;
  readonly #flow: FlowType<any, any>;

  constructor(flow: FlowType<any, any>, state: object, now = "2027-01-01T00:00:00Z") {
    this.#flow = flow;
    this.address = `${flow.type}/r1`;
    this.state = state as FlowState;
    this.now = now;
  }

  /** One turn with this message; a failed one changes nothing. */
  async turn(type: string, payload: unknown = {}, more: Partial<TurnMessage> = {}, signal = new AbortController().signal) {
    const message = {
      ...{ id: "host", type, payload, to: this.address, from: null, deliverAt: this.now, correlationId: null, headers: {} },
      ...{ seq: 1, attempt: 1, failures: 0, lostClaims: 0, lastError: null, retry: null, causedBy: null, retention: null },
      ...{ notification: false, ...more },
    };
    const lease = {
      ...{ actor: this.address, epoch: 1, version: 1, ttl: "PT30S", message, state: this.state },
      ...{ claimedAt: this.now, leaseUntil: this.now },
    };
    const answer = answers.lease(parseExact(writeJson({ result: "leased", leases: [lease] })));
    const leased = (answer.result === "leased" && answer.leases[0]) as TurnLease;
    const { report } = await this.#flow.execute(leased, "w", signal, {
      log: text => void this.logged.push(text),
    });
    if (report.kind === "failed") this.failed.push({ reason: report.reason, retryable: report.retryable });
    if (report.kind !== "returned") return report;
    const { sends = [], creates = [], cancels = [] } = report.effects;
    if (report.state.kind === "set") this.state = parseJson(writeJson(report.state.value)) as FlowState;
    this.stopped = report.state.kind === "stop";
    this.mailbox = this.mailbox.filter(waiting => !cancels.includes(waiting.id));
    for (const send of sends) (send.to === this.address ? this.mailbox : this.sent).push(send);
    this.created.push(...creates);
    return report;
  }

  /**
   * Runs the armed turns, each at its time, until the run waits for something from outside, ends or fails a turn. With
   * `by` no turn runs that is due later.
   */
  async go(by?: string): Promise<this> {
    while (!this.stopped) {
      const [next] = this.mailbox;
      if (!next || (by && next.deliverAt && next.deliverAt > by)) break;
      this.mailbox.shift();
      if (next.deliverAt && next.deliverAt > this.now) this.now = next.deliverAt;
      const { id, type, payload, retry, correlationId } = next;
      const more = { id, retry: retry ?? null, correlationId: correlationId ?? null } as Partial<TurnMessage>;
      if ((await this.turn(type, payload, more)).kind === "failed") break;
    }
    return this;
  }

  /** Starts the run and goes on as {@link go} does. */
  async start(): Promise<this> {
    await this.turn("Continue");
    return this.go();
  }
}
