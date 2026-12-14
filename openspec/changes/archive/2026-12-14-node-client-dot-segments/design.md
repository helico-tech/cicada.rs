# Keep node lookup in one URL segment

## Decisions

1. `ActorClient::node` accepts a `NodeId`. A node ID can be a single dot or two dots. The client's
   path encoder preserves dots (ADR 0021), and the URL parser then removes the segment or the
   parent segment. Escaping dots also normalizes away. Check the original ID with the private
   `check_segment` helper already used for messages and projections before parsing any URL.
   Return `ClientError::Invalid` with the offending ID and send no request. Describe it in rustdoc.

2. Reject only those two complete segments. Preserve the existing encoder and the base URL path.
   A slash remains encoded, a literal percent sign is data, and an embedded dot such as in
   `n.2` stays a dot. Keep typed missing-node handling and response decoding unchanged. The
   client has no alternative unambiguous node route. Do not restrict the store's IDs or node
   query filters, change the router, or add a new public error type (ADR 0015).

## Verification and docs

Exercise the public client against a recording server under a path prefix. Count all requests
including wrong paths. Check the exact encoded path of ordinary IDs. Cover general HTTP client
behavior with ClusterApiTest. No API, wire or guarantee changes, and no existing doc block, link,
guarantee row or skill route breaks. Hand off this lookup limitation to the HTTP guide.
