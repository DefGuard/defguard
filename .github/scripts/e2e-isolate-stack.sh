#!/usr/bin/env bash
# Give this job's E2E stack its own compose project and free host ports. Several
# jobs, from any branch, can share one runner host and its Docker daemon, so
# fixed names and ports let one job reuse or block another job's stack.
set -euo pipefail

job=${1:?usage: e2e-isolate-stack.sh <job-name>}
env_file=${GITHUB_ENV:-/dev/stdout}

project="defguard-e2e-${GITHUB_RUN_ID:-local}-${GITHUB_RUN_ATTEMPT:-1}-${job}"
echo "COMPOSE_PROJECT_NAME=${project,,}" >> "$env_file"

# Ask the kernel for four distinct free ports. Another process could take one
# before compose binds it; that fails this job's startup loudly instead of
# sharing a stack.
read -r core_port edge_port mailpit_port db_port < <(
  node -e '
    const net = require("net");
    const servers = Array.from({ length: 4 }, () => net.createServer());
    Promise.all(
      servers.map((s) => new Promise((resolve) => s.listen(0, () => resolve(s.address().port)))),
    ).then((ports) => {
      console.log(ports.join(" "));
      servers.forEach((s) => s.close());
    });
  '
)

{
  echo "E2E_CORE_PORT=$core_port"
  echo "E2E_EDGE_PORT=$edge_port"
  echo "E2E_MAILPIT_PORT=$mailpit_port"
  echo "E2E_DB_PORT=$db_port"
} >> "$env_file"
echo "E2E stack ${project,,} uses core=$core_port edge=$edge_port mailpit=$mailpit_port db=$db_port"
