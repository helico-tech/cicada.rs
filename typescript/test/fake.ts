import { Cicada, type CicadaOptions } from "../src/index.ts";

/** A request as the fake node got it. */
export interface Seen {
  method: string;
  /** The path with its query. */
  path: string;
  headers: Record<string, string>;
  /** The body as text, or null. */
  body: string | null;
  init: RequestInit;
}

/** What the fake node does with a request: an answer, or an error as `fetch` throws it. */
export type Reply = Response | Error | ((seen: Seen) => Response | Promise<Response>);

/** A client whose `fetch` gives `replies` in turn, the last one for ever, and the requests it got. */
export function fake(replies: Reply | Reply[], options: CicadaOptions = {}): { cicada: Cicada; seen: Seen[] } {
  const queue = [replies].flat();
  const seen: Seen[] = [];
  const cicada = new Cicada("http://node:8080/api/", {
    retryDelayMs: 1,
    ...options,
    fetch: async (url, init = {}) => {
      const request: Seen = {
        method: init.method ?? "GET",
        path: String(url).replace("http://node:8080/api", ""),
        headers: Object.fromEntries(new Headers(init.headers)),
        body: (init.body as string | null) ?? null,
        init,
      };
      seen.push(request);
      const reply = queue.length > 1 ? queue.shift() : queue[0];
      if (reply === undefined) throw new Error("the fake has no answer");
      if (reply instanceof Error) throw reply;
      return typeof reply === "function" ? reply(request) : reply.clone();
    },
  });
  return { cicada, seen };
}

/** A JSON answer; a string is the text as it is. */
export function json(body: unknown, status = 200, headers: Record<string, string> = {}): Response {
  const text = typeof body === "string" ? body : JSON.stringify(body);
  return new Response(text, { status, headers: { "content-type": "application/json", ...headers } });
}

export const empty = (status = 204): Response => new Response(null, { status });

/** A problem document of the node. */
export function problem(status: number, slug: string, detail = "why"): Response {
  return json({ type: `urn:cicada:problem:${slug}`, title: slug, status, detail, instance: "/x" }, status);
}

/** What `fetch` throws when the node cannot be reached. */
export const refused = (): Error => new TypeError("fetch failed", { cause: new Error("connect ECONNREFUSED") });

/** A reply that never comes: it fails when the signal of the request aborts, or after 3 seconds if none does. */
export function hang({ init }: Seen): Promise<Response> {
  return new Promise((_resolve, reject) => {
    // The client's timers do not keep the process alive, and a fake request holds no socket that does.
    const alive = setTimeout(() => reject(new Error("the request had no limit")), 3_000);
    init.signal?.addEventListener("abort", () => {
      clearTimeout(alive);
      reject(init.signal?.reason);
    });
  });
}

/** Keeps the program busy for 2.5 seconds, 60 ms from now: longer than a wait gives its last read. */
export function blockProgram(): void {
  setTimeout(() => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 2_500), 60);
}

/** Lets every promise that can go on do so. */
export async function settle(): Promise<void> {
  for (let i = 0; i < 20; i++) await new Promise(setImmediate);
}

export const bytes = (text: string): Uint8Array<ArrayBuffer> => new TextEncoder().encode(text);

/** An event stream that gives `chunks`, then ends, breaks off, or stays open until the request is aborted. */
export function stream(chunks: string[], then: "end" | "break" | "stay" = "end"): Reply {
  return ({ init }: Seen) => {
    let cut = () => {};
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        init.signal?.addEventListener("abort", () => controller.error(init.signal?.reason));
        cut = () => controller.error(new Error("other side closed"));
      },
      pull(controller) {
        const chunk = chunks.shift();
        if (chunk !== undefined) controller.enqueue(bytes(chunk));
        else if (then === "end") controller.close();
        else if (then === "break") cut();
      },
    }, { highWaterMark: 0 });
    return new Response(body, { headers: { "content-type": "text/event-stream; charset=utf-8" } });
  };
}
