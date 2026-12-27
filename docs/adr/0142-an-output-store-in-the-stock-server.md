# 0142. An output store in the stock server

Date: 2026-12-27

## Status

Accepted (2026-12-27, task M22). Amends [ADR
0116](0116-a-container-in-one-call-and-a-request-that-is-stopped-with-its-run.md): a `Run` can name files to keep.
Builds on [ADR 0108](0108-a-typescript-package-in-this-repository.md), [ADR
0110](0110-a-stored-container-log-is-capped.md) and [ADR 0141](0141-the-stored-files-of-a-container-job.md).
No guarantee changes. Amended by [ADR 0148](0148-agent-runs-in-the-stock-server.md) (2026-12-27): a worker over HTTP
uses a folder that the user names and removes nothing, and the removal leaves what still runs.

## Context

The stock server had no output store. When a container was gone, all but the last 200 lines of its log were gone too,
and a request to `cicada.container` could not ask for a file. Whoever wanted a report wrote a host in Rust, which the
stock server is there to avoid.

## Decision

- **`outputs` on a `Run`**: the path of a folder or of one file in the container, whose files are stored at the end,
  with the default limits of a job: 1,000 files and 64 MiB. A request cannot raise them. `cicada.container` goes to
  version 2. A path that names no file ends the run `notStarted`, as another mistake in a request does.
- **`CICADA_OUTPUTS`** is a folder, `s3://bucket/prefix` or `none`. The image uses `/data/outputs`; outside it the
  default is `none`, as a program should not fill the folder where it was started. Another address is an error, which
  does not show the text, as an address can hold a password.
- **The image names its folder in a variable of its own**, `CICADA_IMAGE_OUTPUTS`, which counts while `CICADA_OUTPUTS`
  is unset or blank. A Compose file passes a blank `CICADA_OUTPUTS`, which would hide a default of the image under the
  same name. And a worker over HTTP can tell a folder of the user from that of the image.
- **An S3 store is set by the `AWS_…` variables** that other programs use, so a role of the machine works too.
- **The store is checked at the start.** The folder takes a probe and removes it. The bucket must refuse to overwrite
  an object, on which the order of a stored log rests, within 30 seconds. A server that fails the check does not start:
  else the first container shows the mistake, when its log is lost. The `AWS_…` variables are checked before that, as
  the client of S3 panics on an address or a header that cannot be. An error names the variable and not its value.
- **A panic of the client of S3 stays in its call.** It panics on more than a list can hold, such as a token file that
  ends in a newline. At the start that is the error of the check. Later the call fails as when the store does not
  answer, in a job, a route or a task, and the server goes on. Of such a panic only the place is logged, as its text can
  hold a value. One in a background task of the HTTP library is outside the call: it is printed as any other, and the
  server goes on.
- **The folder of the image is no such mistake**, as the user did not choose it. When the server cannot write there, it
  warns and keeps nothing new. The volume can be read-only, or root's after a start with the Docker socket, and a server
  that runs no containers must go on.
- **What is old goes by its age alone**, at the start and then each hour, after `CICADA_OUTPUTS_KEEP_DAYS`, 30 by
  default. It starts once the server has started, as a start that is refused should remove nothing. Only when the folder
  takes nothing does it come before that, for at most 5 seconds, and the folder is tried again: nothing else frees a
  full volume. It goes on each hour when that fails too. It stops between two containers when the server stops. A bucket
  with several nodes is looked through by each of them, which costs some requests and does no harm.
- **An archiver copies the logs of running containers**, so that another node can show them, and a container that is
  removed by hand leaves its log. A server without Docker is not wrong, so until Docker answered once the archiver waits
  and says so one time.
- **A worker over HTTP uses no folder**, as the node that serves the routes could not read it. It warns when the user
  set one. A node on PostgreSQL uses its folder and warns, as it can be the only node.

Not taken: a retention on the job's actor (`output_retention`), which keeps an actor until its files are gone, while
`Containers::run` deletes it; limits in the request, as whoever may send one could fill the disk; the other object
stores of `ObjectOutputStore`, each with its own variables, until someone needs one: a host in Rust can use them.

## Consequences

- One address belongs to one server, the nodes on one store with their workers. The stored name of a container has only
  its prefix and its key, and the removal goes over the whole address, so two servers would remove each other's outputs.
- The volume of the image now holds logs and files next to the SQLite store, and a volume that is full stops both.
  [The upgrade guide](../how-to/upgrading.md#upgrade-to-0420) says how much it is and how to turn it off.
- A `read` token opens the whole logs and the files, no longer the last lines alone.
- Deleting a container job leaves its log and files until they are old.
