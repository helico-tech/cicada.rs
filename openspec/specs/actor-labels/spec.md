# actor-labels Specification

## Purpose
Labels describe an actor, as its address identifies it and its parent owns it (ADR 0098): name and value pairs set
at its create and fixed for its life, which a child inherits from its parent at the commit.

## Requirements

### Requirement: An actor has labels fixed at its create

Each actor SHALL have a map of labels, name to value, set only at its create and never changed during its life. A
label name SHALL match `[a-z][a-z0-9._-]*` and be at most 100 characters; a value SHALL be 1 to 100 characters with
no control character. An actor SHALL have at most 16 labels, inherited ones included. Every create SHALL take labels:
in a turn, from `ActorSystem`, a flow's `Target`, `PUT /actors/{type}/{key}` and a remote report.

#### Scenario: Create with labels

- **WHEN** a turn creates an actor with `CreateOptions::new().label("repo", "monorepo")`
- **THEN** the actor's snapshot, `ActorView` and `cicada get actor` show the label `repo=monorepo`
- **WHEN** an actor is created without labels, or existed before the migration
- **THEN** it has none

#### Scenario: Reject labels beyond the bounds

- **WHEN** a create has a name outside the rule, an empty value, a value with a control character, or more than 16
  labels of its own
- **THEN** the call fails: `TurnError::Invalid` in a turn, `OpError::Invalid` and 400 outside one, and a remote
  report is invalid
- **AND** nothing of the call is buffered or created

#### Scenario: Keep the labels of an existing actor

- **WHEN** an actor that exists is created again with other labels or none
- **THEN** it keeps its own labels, as it keeps its state, parent and pin
- **WHEN** two creates of one address in one turn have different labels
- **THEN** the second call returns `TurnError::Invalid`, and a remote report with both is invalid
- **WHEN** an actor is deleted and created again
- **THEN** the new life has the labels of its new create

### Requirement: A child inherits its parent's labels

A child create SHALL give the child its parent's stored labels and its own, its own value winning for a name in both.
The store SHALL merge them at the commit from the parent's row, for every child create, typed or raw, local or
remote. A child create whose merge has more than 16 labels SHALL make the commit `Rejected`, whether the child exists
or not. An independent create SHALL inherit nothing.

#### Scenario: Inherit and override

- **WHEN** an actor with labels `repo=monorepo, kind=run` creates a child with `kind=fetch`
- **THEN** the child has `repo=monorepo, kind=fetch`
- **AND** a grandchild created by that child without labels has `repo=monorepo, kind=fetch`

#### Scenario: Refuse too many labels after the merge

- **WHEN** a parent with 12 labels creates a child with 5 new names
- **THEN** the commit is `Rejected`, the turn fails, and nothing of the commit is applied
- **AND** the same holds when that child exists already

#### Scenario: Independent creates inherit nothing

- **WHEN** an actor with labels creates an independent actor without labels
- **THEN** the new actor has no labels

### Requirement: Labels on the wire are optional on a create and always on a view

`labels` SHALL be a JSON object of name to value. It SHALL be optional on `PUT /actors/{type}/{key}` and on a remote
report's `ActorCreateView`, and left out when empty, so that existing request bytes and fixtures stay the same; on a
create, `{}` and `null` SHALL mean none. It
SHALL always be written on `ActorView`, `{}` for none, and a view without it SHALL read as `{}`.

#### Scenario: Old bytes stay

- **WHEN** a create without labels is serialized
- **THEN** its JSON has no `labels` field and equals the bytes of the previous version

#### Scenario: A report with labels to an older server

- **WHEN** a worker sends a report whose create has labels to a server of the previous version
- **THEN** the server refuses the report, so servers are upgraded before workers that send labels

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
