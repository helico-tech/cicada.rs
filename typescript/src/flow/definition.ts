// What `defineFlow` was given, kept for `testFlow` (`@helico-tech/cicada/testing`), which runs the flow with other calls.
import type { Duration } from "../duration.ts";
import type { RetryPolicy } from "../send.ts";
import type { Codec } from "../worker/actor.ts";
import type { Cleanup, Step } from "./step.ts";

/** The definition of a flow, with its types left out. */
export interface FlowDefinition {
  type: string;
  version?: number;
  input: Codec<any>;
  output?: Codec<any>;
  signals?: Record<string, Codec<unknown>>;
  retry?: RetryPolicy;
  keep?: Duration;
  run(step: Step, input: any): Promise<any>;
  onCancel?(cleanup: Cleanup, input: any): Promise<void>;
}

const definitions = new WeakMap<object, FlowDefinition>();

/** Keeps the definition of `flow`. */
export function remember(flow: object, definition: FlowDefinition): void {
  definitions.set(flow, definition);
}

/** The definition that `flow` was made from. */
export function recall(flow: object): FlowDefinition {
  const definition = definitions.get(flow);
  if (!definition) throw new TypeError("testFlow takes a flow that defineFlow made");
  return definition;
}
