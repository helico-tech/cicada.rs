Verdict: not yet

## Blocking

1. **Docker does not refuse `vm.swappiness` at create** (design decision 3; container-docker "A sysctl Docker refuses"). Checked on Docker 29.4 through the API: create is 201, and start fails with a 500 ("not in a separate kernel namespace"). That 500 maps to `Other`, so the actor counts runtime errors and does not end `notStarted`. The same happens for `bogus.name` and `""`. My pick: both runtimes refuse, before any call, a name outside runc's namespaced set (`kernel.msgmax|msgmnb|msgmni|sem|shmall|shmmax|shmmni|shm_rmid_forced`, `kernel.hostname|domainname`, `fs.mqueue.*`, `net.*`). The other way is to match Docker's start message and map it to `InvalidSpec`, but that is fragile.
2. **The value check refuses valid sysctls** (decision 3; container-runtime "A spec can set namespaced sysctls"). `net.ipv4.ip_local_port_range=40000 50000` and `net.ipv4.ping_group_range` need a space, and Docker applied the first one. Refuse only control characters in values.
3. **The change contradicts an existing spec.** container-docker "A missing image is pulled" says `create` SHALL pull a missing image, which `Never` breaks. Make it a MODIFIED requirement that applies under `IfMissing`.
4. **The probe fix is an open "or", and neither option tests the host** (design decision 5; proposal). I confirmed that Docker gives `.1` to the first container on an isolated network. If another container starts first, the probe dials that container, which is not listening, so it exits 1 anyway. Decide what the test proves. For example: the isolated network has no gateway in its IPAM, and the probe's only route is on-link. Keep the internal control.

## Notes

- Say whether the sysctl check runs before or after the existing-name lookup, on both runtimes. Docker's env-name check runs after the lookup, and the spec says "before anything is made".
- E2E for `Never`: the test says "`docker events` (or the error message)". Pick one. A pull error's message starts with `pull `.
- E2E for `Always`: the test needs Docker Hub, and its local-only tag must not exist there. Use a unique name.
- The handoff should name `containers.md` line 108 ("pulling a missing image").
- The size is fine under ADR 0083. Give the probe fix its own task.

## Questions for the owner

None.

## Not checked

Docker 25–28 (I tested only 29.4), `net.*` sysctls with `Networking::None`, and any build.
