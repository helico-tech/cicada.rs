# Quickstart: an actor and a flow in TypeScript

One actor, and one flow with a step of code, a message to the actor, a sleep, a signal and a container. A worker hosts
both, and a script starts the flow and waits for its end. [The guide](../../../docs/guide/typescript.md) explains each
part.

You need Node 26 or later or Bun 1.5.0 or later, Docker (for the container step) and a `cicada-server` binary. The guide to
[the stock server](../../../docs/guide/server.md) says where to get one.

## Run it

Copy this folder, and install the package in it. The package is a file of each release, so sign in with `gh auth login`
first, and name the version that your node runs:

```sh
gh release download vX.Y.Z --repo helico-tech/cicada.rs --pattern 'cicada-typescript-*.tgz'
npm install ./cicada-typescript-vX.Y.Z.tgz
```

Then three commands, each in a terminal of its own:

```sh
cicada-server dev        # a node on 127.0.0.1:8080, with a store in ./.cicada, and no token
node worker.ts           # hosts the actor and the flow
node start.ts Ann        # starts a run, signals it and waits
```

With Bun, install the file with `bun add` and start the two programs with `bun worker.ts` and `bun start.ts Ann`.

The last one prints, after about two seconds and the start of the container:

```text
started quickstart.welcome/welcome-Ann-1700000000000
{ greeting: 'Welcome, Ann!', approvedBy: 'you' }
{ greeted: 1 }
```

The first run pulls `busybox:1.37.0`, which takes a moment. Start the three programs against another node with
`CICADA_SERVER=http://host:8080`. A node that asks for tokens needs `CICADA_TOKEN` too: a `worker` token for
`worker.ts`, and one with the scopes `read,worker` for `start.ts`, which also reads the actor's state.

## The files

| File | What it is |
| --- | --- |
| `flow.ts` | The actor `quickstart.greeter` and the flow `quickstart.welcome` |
| `worker.ts` | The worker that hosts both and asks the node for their turns |
| `start.ts` | A client that starts a run, sends it the signal `approval` and awaits its output |

Stop `worker.ts` while the flow sleeps and start it again: the run goes on where it was, and the actor is greeted once.
The files are plain TypeScript, which Node 26 and Bun run as they are. To check the types as well, install `typescript` and
`@types/node` and run `npx tsc -p .` here.
