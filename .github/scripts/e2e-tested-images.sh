#!/usr/bin/env bash
# Record which Defguard images an e2e run tests: image, digest and the version the binary
# reports (for core and gateway with the commit it was built from, e.g. 2.3.0+66e76ba).
# Prints JSON. The e2e jobs save it as e2e/results/tested-images.json next to Playwright's
# results.json, so the e2e results collected in DefGuard/testing can show what was tested.
#
# Usage: e2e-tested-images.sh <compose file>   (after the images are pulled)

set -euo pipefail

compose_file=${1:?compose file}

while read -r image; do
  [[ $image == ghcr.io/defguard/* ]] || continue
  name=${image#ghcr.io/defguard/}
  name=${name%%:*}
  digest=$(docker image inspect --format '{{index .RepoDigests 0}}' "$image" 2> /dev/null || true)
  entrypoint=$(docker image inspect --format '{{index .Config.Entrypoint 0}}' "$image" 2> /dev/null || true)
  version=""
  if [[ -n $entrypoint ]]; then
    # "defguard 2.3.0+66e76ba" -> "2.3.0+66e76ba"
    version=$(docker run --rm --network none --entrypoint "$entrypoint" "$image" --version 2> /dev/null | head -n 1 || true)
    version=${version##* }
  fi
  jq -n --arg name "$name" --arg image "$image" --arg digest "${digest#*@}" --arg version "$version" \
    '{name: $name, image: $image, digest: $digest, version: $version}'
done < <(docker compose --file "$compose_file" config --images | sort -u) | jq -s .
