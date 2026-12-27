# 0141. The stored files of a container job over HTTP

Date: 2026-12-27

## Status

Accepted (2026-12-27, task M21). Builds on [ADR 0132](0132-container-jobs-over-http.md) and
[ADR 0138](0138-the-log-of-a-container.md). No guarantee changes.

## Context

The files that a container left went into the output store at its end, and only Rust code of the host could read them
there. Whoever wanted a report, or the patch of an agent, wrote a route for it.

The contents and the names of these files come from a container, so from code or an agent that nobody checked. They are
served at the address of the node, where an application can have its cookies and its own pages. An HTML file that the
browser opens there could act as the user.

`OutputStore::read_file` gives a file whole. A job may leave 64 MiB by default and a host may allow more, so a few
downloads at once would fill the memory of the node.

## Decision

- **Two routes**: `GET /containers/{type}/{key}/files` lists the files with size and mode, and `…/files/content?path=`
  gives the contents of one. The path is a query parameter, because it has slashes, and a proxy may clean up slashes
  and dots in the path of a URL.
- **Always an attachment.** `Content-Disposition` says `attachment` for every file, so that a browser saves it. The name
  is there twice, after RFC 6266: `filename` with ASCII letters, digits, dot, hyphen, underscore and space, and `_` for
  each other character, and `filename*` with the whole name percent-encoded. A quote or a `;` in a name so stays in the
  name.
- **A type only for what cannot run.** Text files by their extension, and PNG, JPEG, GIF and WebP, get their type. All
  else, HTML and SVG first, is `application/octet-stream`. `X-Content-Type-Options: nosniff` keeps a browser from its
  own guess.
- **`open_file` on the store** gives the size and a stream of the contents. Its default reads the file whole, so a store
  of a host goes on working. The folder and the object store read as the client reads.
- **A file that breaks off is not whole.** The status and `Content-Length` are sent before the contents. When the store
  fails after that, the node ends the connection before that length and logs why. A client sees an error, not a short
  file.
- **The list says what is not there.** `complete` is false until the job has ended, as its files are stored then.
  `stored` says whether files of this job are kept at all. A node without the store answers with an empty list, as one
  without Docker does for a log.
- **A job whose actor is gone** still has its files, when the host named its type. It is a `404` only when neither a
  file nor a line of its log is stored. A job that did not get its container, because another one had the name, shows
  none, as they are not its own.
- **Scope `read` alone.** One job and its log take a `worker` token too. The files do not: the key of a job is easy to
  guess, and a worker has no need of the files of others.

Not taken: a folder of the files as paths of the URL, as such links make a browser follow one page to the next; a link
to the object store, as not every store has one and it goes past the token; ranges, as no client needs them yet; files
of a running container and an archive of all files, which the task left out.

## Consequences

- Whoever has a `read` token can read every stored file. Those of an agent run hold the prompt, what the agent saw and
  sometimes a secret. A `read` token could see the state of every actor before.
- A page cannot show a stored file in place, such as a coverage report in HTML. It has to be saved first, or served by
  the host at another address.
- A store that wraps another should pass `open_file` on. Without that it works, and holds each file whole.
- `cicada download` is a built-in command, so a host cannot name one of its own `download`.
