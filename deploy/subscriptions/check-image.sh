#!/usr/bin/env bash
set -euo pipefail
image=${1:?pass the built image}
token=$(openssl rand -hex 32)
container=$(docker run -d -p 127.0.0.1::8080 -e LABUI_TOKEN="$token" -e LABUI_AI_KEY=fixture -e LABUI_CHAT_MODEL=fixture -e LABUI_EMBED_MODEL=fixture -e LABUI_EMBED_DIM=1024 "$image")
trap 'docker logs "$container"; docker rm -f "$container" >/dev/null' EXIT
url=http://$(docker port "$container" 8080/tcp)
# Docker accepts connections before the engine listens, so early requests are reset, not refused.
curl -fsS --retry 20 --retry-delay 1 --retry-all-errors "$url/settings" | grep -q 'id="root"'
headers=(-H "Authorization: Bearer $token" -H "X-LabUI-Subject: user_one")
curl -fsS -X PUT "${headers[@]}" "$url/api/hosted/assignment" | grep -q assigned
curl -fsS "${headers[@]}" "$url/api/dashboard" > /dev/null
curl -fsS "${headers[@]}" "$url/api/settings/generation" | grep -q openai_compatible
test "$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $token" -H 'X-LabUI-Subject: user_two' "$url/api/dashboard")" = 403
test "$(curl -s -o /dev/null -w '%{http_code}' "$url/api/dashboard")" = 401
