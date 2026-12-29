# Cicada

An agent run can have a name for its container and stored outputs before the agent starts.

## Language

**Agent run**:
A task given to an agent, from the initial request to the outcome. An agent run can end without the agent ever starting.

**Run facts**:
What is known about an **agent run** so far, such as its **container key**, whether it made a **start request**, and how it ended. A fact about the request is not proof that the agent ran.

**Container key**:
The identity an **agent run** chooses for its agent’s container within the container type. Having a key does not mean the run has asked for the container.

**Start request**:
An **agent run**’s request to start its agent’s container. A request does not mean the agent’s program ran.
_Avoid_: Agent started

**Stored name**:
The name under which the output store keeps a container’s log and files. It is distinct from the **container key** and the container’s name in the runtime.

**Stored prefix**:
The beginning shared by the **stored names** of containers whose names start with a given prefix. Other containers can share it too, so it cannot prove which **agent run** owns an output.
