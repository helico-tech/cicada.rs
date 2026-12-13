# Recording for door-subscription-token

Not made. Task 3 (design, decision 5) runs one Haiku run through the door with a subscription's token only when the
change loop's prompt gives the token's path; this build's prompt gave none (K2 not answered). No token or key file was
looked for, read or created, and no request reached the API.

The change lands on its tests before a fake upstream (`crates/cicada-sandbox/tests/door.rs`:
`a_subscriptions_token_is_swapped_in_with_its_beta` and
`a_subscriptions_door_takes_only_the_run_token_and_a_keys_door_not_its_beta`). That the API takes the door's header set
(`Authorization: Bearer` with `oauth-2025-04-20`, no `x-api-key`) for a token of `claude setup-token` is not yet
checked against the API; the guide says so. A later run with a token records its outcome here.

## The first real run (Factory, 2026-12-13)

Factory, the first consumer of the agent runs, made the run on the owner's Mac (OrbStack, Docker 29.4) with Cicada
v0.40.1: a Claude Code run with `keyKind = "oauthToken"`, the developer's own subscription token taken from Factory's
secret store, and the model `claude-sonnet-5-5`. Factory reported the numbers below; this session saw no token and no
raw request.

- The run ended `completed`, exit 0, with a result its schema accepts; from checkout to end about 9 s.
- The door: 4 requests to `/v1/messages`, no refusal, budget not exceeded, cost 63,019,100 nano-USD. Claude Code's
  own usage event said $0.0630191: the same to the nano-dollar. Tokens: input 10, output 910, 5-minute cache writes
  19,342, 1-hour cache writes 0, cache reads 55,441.
- The credential: the token's value, and two 16-character pieces of it, were in none of 50 files (the store, the
  outputs, the copied `/out`, the node's and the CLI's logs). The agent container's environment held only `HOME`,
  `HOSTNAME`, `NODE_VERSION`, `PATH`, `PWD` and `YARN_VERSION`, and no file under `/in`, `/out`, `/work` or `$HOME` held
  `sk-ant-` text. The agent container was on its run's network only; the door was on it and on the egress network.

So the API takes the door's header set (`Authorization: Bearer` with `oauth-2025-04-20`, no `x-api-key`) for a
subscription's token. K2's own Haiku run is not needed.
