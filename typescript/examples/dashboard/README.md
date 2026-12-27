# Dashboard: an overview of a node in TypeScript

One script that shows what a node does: its flow runs with their counts, the failures that nobody handled yet, its
workers, and the log of a running container. It changes nothing, so a `read` token is enough. It is the start of a UI or
a script of your own: [Build a UI or a script](../../../docs/guide/http.md#build-a-ui-or-a-script) explains each call,
and how to keep a screen up to date.

You need Node 26 or later or Bun 1.5.0 or later, and the address of a node. `cicada-server` has all that the script shows. On another host it
leaves out the runs or the containers when the host keeps no list of them, or did not add the routes that read it.

## Run it

Copy this folder, and install the package in it. The package is a file of each release, so sign in with `gh auth login`
first, and name the version that your node runs:

```sh
gh release download vX.Y.Z --repo helico-tech/cicada.rs --pattern 'cicada-typescript-*.tgz'
npm install ./cicada-typescript-vX.Y.Z.tgz
```

Then start it with the node and the token. Without the two variables it asks `http://127.0.0.1:8080` without a token,
as `cicada-server dev` runs:

```sh
CICADA_SERVER=https://actors.internal CICADA_TOKEN=… node dashboard.ts
```

```text
node-87dbb0b6 runs cicada-server 0.42.0 on Cicada 0.42.0

FLOW RUNS: 1 running, 1 failed
shop.report  1 running, 1 failed, 0 done
2026-12-27T07:36:08.844956Z  running  shop.report/june  -
2026-12-27T07:36:08.782407Z  failed  shop.report/may  no orders for May

OPEN FAILURES: 1
2026-12-27T07:36:08.681117Z  shop.mailer/ann%40example.com  Send  mail.shop.test:25: connection refused

WORKERS: 1
worker-1  alive  0 of 16 turns  vm-1  node 26.15.1

LOG OF cicada.container/june-build-ad862fde, from container
month 1 done
month 2 done
\u{1b}[32mall done\u{1b}[0m
ended: succeeded
```

A run that will not go on by itself says `stuck`. The log is that of the container job that was created last among those
that run. The script follows it until the job ends; stop it with Ctrl-C.

## What it takes care of

- **It asks the node what it has**, with `cicada.node()`, before it shows runs and containers: `operations` names the
  routes, and `projections` the lists.
- **It reads one page of each long list**, the newest ten. `complete` tells whether the node still counts the runs.
- **It prints no character that drives a terminal.** The key of an actor, an error and a line of a log are text that
  others wrote. `print` shows control characters and marks that turn the direction of text as `\u{1b}`, also in the
  colours of a log.

The script is plain TypeScript, which Node 26 and Bun run as they are. To check the types as well, install `typescript` and
`@types/node` and run `npx tsc -p .` here.
