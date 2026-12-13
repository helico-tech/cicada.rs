Verdict: pass

Reviewer: claude-opus-5-5 (same family as the builder: owner, no GPT since 2026-11-28).

## Blocking findings

None.

## The rule against the design

`check_message` (`crates/cicada-sandbox/src/door/rules.rs:190`) lets `output_config` through only when the role is the string `system`, and `check_message_output_config` accepts only an object whose keys are all `effort` with a string value. So `{"effort": "<any string>"}` and `{}` pass. Each other form is refused with rule `message` and a 403 that names `output_config`: a non-object (string or null), any other key, a non-string `effort`, and `output_config` on a `user` or `assistant` message or on one with no role or a bad role. This matches decision 1 exactly. The door forwards the map it checked, encoded again (`server.rs:715`), so duplicate keys cannot sneak past the check. A duplicate `role` or `effort` is checked and sent as one value. Every other message key is still refused, and content is still walked. The top-level `output_config` is unchanged and is tracked in `run-effort`'s proposal.

Tasks 1–4 are ticked, and their work is in the diff. All 14 earlier scenarios are kept, and the 2 new ones have tests. `refused_with` also checks that nothing reaches the upstream. The version is 0.38.1 in Cargo.toml, both skills, plugin.json and openapi.json. CHANGELOG is done. No protected docs were edited. The handoff matches the guide's line 757 and the upgrade guide's per-patch headings. "Since 0.37.0" is right: Claude Code 2.1.346 was pinned in 0.36.0, and the door came in 0.37.0.

## Notes

1. The builder's report describes a "departure" that is not in the code. It says a message with no role and an extra key is refused for the role first. In fact the key loop still runs before the role check, as before this change. Such a message is refused for the key, or with "allowed only on a system message" for `output_config`. Behaviour is fine, and nothing committed repeats the claim.
2. `another_output_config_on_a_message_is_refused_naming_it` looks only for the text `output_config`. The `format` and `task_budget` cases could also look for the key's name, to prove the right branch refused them. This is optional.

## Not checked

I ran no tests, clippy, fmt, rustdoc, E2E or gate. I did not repeat the builder's replay of the recording, and I did not open the recording.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
