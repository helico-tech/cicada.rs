## ADDED Requirements

### Requirement: The actor listings filter by labels

`ActorSystem::list_actors`, `list_actors_with_state`, `GET /actors`, `GET /actors/states`, the client's two listings
and `cicada get actors` SHALL take labels next to the prefix. An actor SHALL be listed only when its address starts
with the prefix and it has every given label with the given value. Order, cursors and limit SHALL stay as without
labels. No labels SHALL list as before.

#### Scenario: Filter across types

- **WHEN** `runs.run/a`, `runs.fetch/a` and `runs.run/b` exist, the first two with `finding=f1` and the third with
  `finding=f2`
- **THEN** `GET /actors?label=finding=f1` lists `runs.fetch/a` and `runs.run/a`, in address order
- **AND** `GET /actors?prefix=runs.run/&label=finding=f1` lists only `runs.run/a`

#### Scenario: Every label must match

- **WHEN** a listing gives `repo=monorepo` and `finding=f1`
- **THEN** an actor with only `repo=monorepo` is not listed

#### Scenario: Pages with a filter

- **WHEN** five actors match and the limit is 2
- **THEN** three pages list them all, each `next` the last address of its page, the last page with no `next`

### Requirement: A bad label filter is refused

A label filter SHALL be `name=value`, split at the first `=`, with the name and value bounds of a label, each name at
most once and at most 16 labels. Anything else SHALL be refused: `OpError::Invalid` from `ActorSystem`, 400 over HTTP
(a `ClientError` from the client), a usage error (exit 2) on the command line.

#### Scenario: Refuse a malformed filter

- **WHEN** `GET /actors?label=repo` (no `=`), `label=Repo=x`, `label=repo=` or `label=repo=a&label=repo=b` is asked
- **THEN** the answer is 400 and nothing is listed

#### Scenario: A value may hold an equals sign

- **WHEN** an actor has `expr=a=b` and `GET /actors?label=expr=a%3Db` is asked
- **THEN** the actor is listed

### Requirement: A client knows that the server applied the filter

A server SHALL write the response header `Cicada-Label-Filter: applied` on `GET /actors` and `GET /actors/states` when
the request had a `label` parameter. The client SHALL fail with a `ClientError` when it sent labels and the answer
lacks the header, so an older server that ignores `label` never yields an unfiltered list.

#### Scenario: An older server ignores the filter

- **WHEN** the client lists with `repo=monorepo` and the server answers 200 without the header
- **THEN** the client returns an error that says the server ignored the label filter
- **AND** `cicada get actors --label repo=monorepo` prints it and exits 1

#### Scenario: A listing without labels

- **WHEN** the client lists without labels
- **THEN** it does not look for the header, so older servers answer as before
