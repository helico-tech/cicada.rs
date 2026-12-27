# 0150. Models, counts and thoughts of an agent run

Date: 2026-12-27

## Status

Accepted (2026-12-27, task N06). Amends [ADR 0097](0097-an-agent-sandbox-research.md), part 7, whose door let through
every model of the catalog, and [ADR 0103](0103-transcripts-are-the-archived-container-log.md), whose transcript always
has the thoughts. No guarantee changes.

## Context

The stock server hosts agent runs for apps that did not write its catalog ([ADR
0148](0148-agent-runs-in-the-stock-server.md)). Three things were unclear or out of their hands:

- An app adds up what its runs cost from `RunEnd.llm`. A door that was killed leaves counts that are too low, or none.
  The end did not say so.
- The door let a run use every model that the catalog prices, and not only those that the run named. Claude Code asks
  for other models by itself. A test of the pinned version 2.1.346 with a made-up LLM shows it: in a run of
  `claude-opus-5-5`, a subagent that is asked for by the name `sonnet`, `haiku` or `fable` asks for
  `claude-sonnet-5-5`, `claude-haiku-5-5` or `claude-fable-5-2`. Its built-in agent types, web search and web fetch use
  the model of the run, but for `statusline-setup`, which uses `sonnet`.
- A team that may not store the thoughts of a model could not leave them out.

## Decision

- **`RunEnd.countsIncomplete` is `true` when the counts of a door may not be all of them**, and is left out otherwise.
  That is when the run asked for a door, and `usage.json` is missing, cannot be read, or is not the last that the door
  wrote. A run that ended `notStarted` does not have it, as its agent never ran.
- **The door says which `usage.json` is its last**: it writes `complete: true` in that one alone. A door that was killed
  never comes to it. An older door image does not write it, so its runs have the sign too. The format stays 1, as a
  reader that does not know the field loses nothing but the sign.
- **What is missing is not estimated.** The end has what the door had counted, or nothing.
- **The door lets through the models that the run named**: its `model`, else the `defaultModel`, and those of its new
  list `harness.models`. The catalog refuses a name that it does not price (`llm.model`). The door holds the `model` of
  a server tool, such as the `advisor`, to the same list.
- **The runner points the model names of Claude Code at these.** `ANTHROPIC_DEFAULT_OPUS_MODEL`, `…_SONNET_…`,
  `…_HAIKU_…` and `…_FABLE_…` get the first model of the run whose ID has that name, and else the `model` of the run. So
  a subagent works in a run that named one model, and `haiku` is Claude Haiku in a run that named one.
- **`[llm] keepThoughts = false` keeps no thoughts.** The runner drops them before it numbers the events, so nothing in
  the log or the transcript shows that one was there. It takes them out of the copy of the session too, the redacted
  ones and the signatures included. A line that held nothing else goes, and the lines after it name the line before it.
  What Claude Code preserved when it compacted the session names only lines that are left. The pinned Claude Code goes
  on from such a session.
- **All thoughts go, and never some of them.** The API takes a conversation without any of its thinking blocks, and the
  model then lacks that reasoning. With only some of them left out, a request can fail
  ([thinking with tool use](https://platform.claude.com/docs/en/build-with-claude/thinking/reference/tool-use),
  [prefix checks](https://platform.claude.com/docs/en/build-with-claude/preserved-thinking/prefix-checks)).
- **A line of Claude Code that starts as an object and is not JSON is dropped then too**, from its output and from the
  session: one that was cut off can hold a thought. So a call of a tool can be missing.
- **The result of a tool is kept as it is.** The runner cannot tell a thought in it from any other text. So the thoughts
  in a file that the agent reads, such as Claude Code's own record of a subagent, are in the log and in the session.
- **`models` and `keepThoughts` are in `run.json` only when they are used.** An agent image that does not know them
  refuses such a run (`badInput`) and does not keep the thoughts all the same. Every other run still works on it.
- **`AGENTS_VERSION` is 8**, once for the three.

## Not chosen

- **An estimate of what is missing.** It would look like a count.
- **A warning when a run asks for a model that it did not name.** The bill would already be there.
- **`CLAUDE_CODE_SUBAGENT_MODEL`.** It sets one model for every subagent, so a run could name no second one.
- **`CLAUDE_CODE_DISABLE_1M_CONTEXT`.** Claude Code asks for the beta `context-1m-2025-08-07` when a short name points
  at Claude Opus 4.6, or at an Opus ID whose version it does not know, and this variable ends that. But it takes the
  long context from other models too. Measured with the pinned version: it compacts a session of Claude Opus 5.5, Sonnet
  5.5 or Fable 5.2 at 175,000 tokens and not yet at 250,000 without the variable, and a session of Claude Haiku 5.5
  fails from 190,000 tokens on. So the catalog names the beta where a model needs it.
- **`keepThoughts` in the spec.** What may be stored is the choice of the operator, and not of the app.
- **Asking the LLM for no thoughts.** It changes how well the model works, and not only what is kept.
- **An event that says that a thought was left out.** It would show when and how often the model thinks.

## Consequences

- **BREAKING.** A run whose subagents use another model names it in `harness.models`. Without it they use the model of
  the run, which can cost more or less.
- **BREAKING.** A host's own `RunPolicy` adds the models of a spec with `ResolvedLlm::models`. `ResolvedLlm::new` gives
  the model of the run alone.
- Build both images again: the door for `countsIncomplete`, and the agent for the model names, `models` and
  `keepThoughts`. On an older agent image a subagent that asks for a model by a name gets a `403`.
- A run that was checked before the upgrade keeps every model of the section, as its door may have started with them.
- `keepThoughts` says nothing about files that the agent writes itself, or about what the provider of the LLM stores.
- A catalog with Claude Opus 4.6 adds `context-1m-2025-08-07` to its `betas`, for the subagents that use it.
- The tests use a made-up LLM. That the API takes a session without its thoughts is from its documentation, and was not
  tried.
