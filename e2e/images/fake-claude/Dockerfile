# The E2E test image of the door (sandbox-door-container): the suite's `claude-code` agent image with a fake `claude`
# that asks the run's door if it is ready. Built by the suite after the agent images:
#   docker build -t cicada-rs-e2e-agent:fake-claude e2e/images/fake-claude
FROM cicada-rs-e2e-agent:claude-code
USER root
# npm's `claude` is a link to Claude Code's script: replace the link, not what it points at.
RUN rm -f /usr/local/bin/claude
COPY --chmod=755 claude /usr/local/bin/claude
USER agent
