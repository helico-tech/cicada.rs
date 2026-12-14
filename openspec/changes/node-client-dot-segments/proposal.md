# Proposal

## Why

`NodeId` permits `.` and `..`. URL parsing removes these segments from a node lookup. A client with
base path `/api` builds `/api/` for the second id. Message and projection lookups already check this.

## What Changes

Apply the client's existing segment check to a node lookup before any request. Test both ids with
a base path and a recording server, and keep ordinary ids with punctuation and slashes working.

Out of scope are changes to stored ids, the node registry, route templates and other clients.

## Order

After `bound-post-handler-io`, before `trim-turn-task-inputs`.

## Impact

Crates: cicada-client
