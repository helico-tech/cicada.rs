## ADDED Requirements

### Requirement: A model's prices can step up past a prompt size

A model's price in the door's file MAY name `above`: a prompt size in tokens and the token prices past it. The door
SHALL count each answer at the step's prices when the answer's prompt (its input, cache-write and cache-read tokens
together) is above that size, and at the model's own prices otherwise; a server tool's request price and the context
window stay the model's own.

#### Scenario: A prompt within the size

- **WHEN** a model's price names `above` with `tokens` 100000, and an answer counts 90,000 input and 5,000 cache-read
  tokens
- **THEN** the door counts it at the model's own prices

#### Scenario: A prompt past the size

- **WHEN** the same model's answer counts 2,000 input, 60,000 cache-write and 50,000 cache-read tokens
- **THEN** the door counts all its tokens at the step's prices

#### Scenario: A cut answer that saw no input

- **WHEN** an answer of a model whose context window is above the step's size is cut before any usage came
- **THEN** the door counts its context window as input at the step's prices

#### Scenario: No step

- **WHEN** a model's price names no `above`
- **THEN** the door counts every answer at the model's own prices, as before
