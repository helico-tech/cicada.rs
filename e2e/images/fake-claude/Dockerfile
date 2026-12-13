# The E2E test image of the door (sandbox-door-container): the suite's `claude-code` agent image with a fake `claude`
# that talks to the run's door. Built by the suite after the agent images:
#   docker build -t cicada-rs-e2e-agent:fake-claude e2e/images/fake-claude
FROM cicada-rs-e2e-agent:claude-code
USER root
# curl, to ask the door's proxy for a tunnel as a program of the agent would. npm's `claude` is a link to Claude Code's
# script: replace the link, not what it points at.
RUN apt-get update \
 && apt-get install -y --no-install-recommends curl \
 && rm -rf /var/lib/apt/lists/* \
 && rm -f /usr/local/bin/claude
COPY --chmod=755 claude /usr/local/bin/claude
COPY --chmod=644 mcp.mjs /usr/local/lib/fake-claude-mcp.mjs
# A key baked into the image, which the runner must replace with the run token.
ENV ANTHROPIC_API_KEY=image-key
USER agent
