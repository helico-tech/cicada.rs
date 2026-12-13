# Recording for door-subscription-token

Not made. Task 3 (design, decision 5) runs one Haiku run through the door with a subscription's token only when the
change loop's prompt gives the token's path; this build's prompt gave none (K2 not answered). No token or key file was
looked for, read or created, and no request reached the API.

The change lands on its tests before a fake upstream (`crates/cicada-sandbox/tests/door.rs`:
`a_subscriptions_token_is_swapped_in_with_its_beta` and
`a_subscriptions_door_takes_only_the_run_token_and_a_keys_door_not_its_beta`). That the API takes the door's header set
(`Authorization: Bearer` with `oauth-2025-04-20`, no `x-api-key`) for a token of `claude setup-token` is not yet
checked against the API; the guide says so. A later run with a token records its outcome here.
