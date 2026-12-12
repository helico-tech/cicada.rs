## ADDED Requirements

### Requirement: The command line prints an actor's tree

`cicada get tree` SHALL print an actor and every actor under it by walking the children route, with the labels that
differ from each parent's, and SHALL stop at its limit with a line that says so.

#### Scenario: A tree of three levels

- **WHEN** an actor has two children and one of them has a child, each child with one label of its own
- **THEN** `get tree` prints four lines in address order under their parents, each child with only its own label

#### Scenario: The limit

- **WHEN** an actor has 10 children and the tree is printed with `--max 5`
- **THEN** five actors are printed, then a line that the walk stopped at 5 actors, and the command exits 0

#### Scenario: From the root

- **WHEN** `get tree --root --max 3` names a grandchild whose grandparent has 5 children
- **THEN** the tree starts at the top actor, holds the path to the grandchild and marks it

#### Scenario: An absent actor

- **WHEN** the named actor does not exist
- **THEN** the command fails with exit 1 as `get actor` does

#### Scenario: A gone child

- **WHEN** a child listed by its parent is deleted before its labels are read
- **THEN** it is printed with `(gone)`, and `gone: true` in JSON

#### Scenario: JSON

- **WHEN** the tree is printed with `-o json`
- **THEN** it is one nested object whose `children` hold the children in address order
