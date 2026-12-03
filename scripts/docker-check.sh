#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

image=${1:-tokenrustage:local}
version=$(scripts/version.sh)
if [[ ${2:-} != --existing ]]; then
    docker build --tag "$image" --build-arg "VERSION=$version" \
        --build-arg "REVISION=${TOKENRUSTAGE_REVISION:-$(git rev-parse HEAD)}" .
fi
[[ $(docker image inspect --format '{{.Config.User}}' "$image") == 65532:65532 ]]
[[ $(docker image inspect --format '{{index .Config.Labels "org.opencontainers.image.version"}}' "$image") == "$version" ]]
[[ $(docker run --rm --network none --read-only "$image" --version) == "tokenusage2 $version" ]]

fixture=$(mktemp -d)
trap 'rm -rf -- "$fixture"' EXIT
mkdir -p "$fixture/input" "$fixture/archive"
printf '%s\n' '{"type":"assistant","timestamp":"2026-03-29T01:00:00Z","requestId":"req_docker","message":{"id":"fixture","model":"claude-sonnet-4-6","usage":{"input_tokens":65,"output_tokens":5}}}' > "$fixture/input/test.jsonl"
sha256sum -- "$fixture/input/test.jsonl" > "$fixture/input.sha256"
container=(
    docker run --rm --network none --read-only --user "$(id -u):$(id -g)"
    --mount "type=bind,src=$fixture/input,dst=/home/usage/.claude/projects,readonly"
    --mount "type=bind,src=$fixture/archive,dst=/archive"
    "$image"
)
snapshot=$("${container[@]}" --json --tz UTC --archive /archive/usage.sqlite)
python3 -c 'import json,sys; assert json.load(sys.stdin)["totals"]["all"]["total"] == 70' <<< "$snapshot"
[[ -s $fixture/archive/usage.sqlite ]]
snapshot=$("${container[@]}" --json --tz UTC --archive /archive/usage.sqlite)
python3 -c 'import json,sys; assert json.load(sys.stdin)["totals"]["all"]["calls"] == 1' <<< "$snapshot"
sha256sum --check "$fixture/input.sha256"
[[ $(docker run --rm --network none --read-only "$image" --demo --once --height 24 | wc -l) -eq 24 ]]
