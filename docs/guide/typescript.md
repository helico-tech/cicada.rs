# TypeScript: use Cicada from Node

The package `@helico-tech/cicada` is for services and scripts written in TypeScript. It talks to a Cicada node over
HTTP. The node keeps the store; a TypeScript program never opens it.

## What it needs

- Node 26 or later.
- A project of ES modules: `"type": "module"` in its `package.json`. There is no CommonJS build.
- A running node that serves the [HTTP API](http.md).

The package has no dependencies. It is not for browsers: a node sends no CORS headers, and its tokens are for
operators and workers.

## What exists so far

| Import | What it holds |
| --- | --- |
| `wire` | The types of every request and answer of the HTTP API, generated from [openapi.json](../openapi.json) |
| `version` | The version of the package, which is the version of the Cicada release it belongs to |

There is no client yet. Until there is one, use the types with `fetch`:

```ts
import type { wire } from "@helico-tech/cicada";

const answer = await fetch("http://127.0.0.1:8080/actors/counter/a", {
  headers: { authorization: `Bearer ${process.env.CICADA_TOKEN}` },
});
if (!answer.ok) {
  const problem = (await answer.json()) as wire.Problem;
  throw new Error(problem.title);
}
const actor = (await answer.json()) as wire.ActorView;
console.log(actor.version, actor.state);
```

`wire.ActorView` is one schema of the API. `wire.paths` and `wire.operations` hold every route with its parameters,
bodies and answers. A property is optional in the type when the API's schema does not require it. The types are not
checked at run time.

The package is not attached to a release yet, so there is nothing to install. To try it, build it from a checkout of
this repository and install the file in your project:

```sh
cd typescript
npm ci
npm pack        # writes helico-tech-cicada-<version>.tgz
```

[ADR 0108](../adr/0108-a-typescript-package-in-this-repository.md) has the plan for the client, the worker, flows and tests.
