#!/usr/bin/env bash
# test-image.sh IMAGE_FILE: loads the container image and runs it in test mode, locked down as in production. Fails
# unless it holds the server and nothing else, runs as a user that is not root, quotes fees, stops cleanly within 10 seconds
# and still has its data after that. It removes its container and its volume, whose names start with AUGUR_TEST_NAME. The
# loaded image stays. Needs docker and curl.
set -euo pipefail
name=${AUGUR_TEST_NAME:-augur-test}-$$
image=$(docker load -i "$1" | sed -n 's/^Loaded image: //p')
[ -n "$image" ] || { echo "$1 holds no image with a name" >&2; exit 1; }

fail() {
  docker logs "$name" >&2 || true
  echo "FAILED: $*" >&2
  exit 1
}

# start FLAG...: runs the server with the flags
start() {
  docker run --detach --name "$name" --volume "$name:/data" --publish 127.0.0.1::8080 --health-start-interval 1s \
    --read-only --cap-drop ALL --security-opt no-new-privileges "$image" "$@" > /dev/null
  address=$(docker port "$name" 8080) || fail "the server ended at once"
  url=http://$address
}

# within_30_seconds COMMAND...: repeats it until it succeeds
within_30_seconds() {
  tries=0
  until "$@"; do
    tries=$((tries + 1))
    [ $tries -lt 30 ] || fail "not within 30 seconds: $*"
    sleep 1
  done
}
healthy() { [ "$(docker inspect --format '{{.State.Health.Status}}' "$name")" = healthy ]; }
quotes() { curl --silent --fail --max-time 10 "$url/fees" | grep "$1" > /dev/null; }

stop() {
  docker stop -t 10 "$name" > /dev/null
  code=$(docker inspect --format '{{.State.ExitCode}}' "$name")
  [ "$code" = 0 ] || fail "exit $code at the stop. 137 means that it had to be killed"
}

trap 'docker rm --force --volumes "$name" > /dev/null; docker volume rm --force "$name" > /dev/null' EXIT

user=$(docker image inspect --format '{{.Config.User}}' "$image")
echo "$user" | grep -Eqx '[1-9][0-9]*:[1-9][0-9]*' || fail "the user is '$user', not two numbers above 0"

start --test-mode --interval-secs 1
# Docker itself adds the files that are left out here.
files=$(docker export "$name" | tar -t | grep -Ev '/$|^\.dockerenv$|^dev/|^etc/(hostname|hosts|mtab|resolv\.conf)$')
[ "$files" = bin/bitcoin-augur-server ] || fail "the image holds other files than the server: ${files//$'\n'/ }"

within_30_seconds healthy
curl --silent --show-error --fail --max-time 10 --write-out '\n' "$url/health"
within_30_seconds quotes '"fee_rate"'
stop

docker rm "$name" > /dev/null
# This server has no node, so its quotes can only come from the volume.
start --data-dir mempool_data_test --init-from-store --rpc-url http://127.0.0.1:9 --rpc-username nobody
within_30_seconds quotes '"fee_rate".*"stale":true'
health=$(curl --silent --max-time 10 --output /dev/null --write-out '%{http_code}' "$url/health")
[ "$health" = 503 ] || fail "/health answers $health without a node"
stop
echo "$image passed"
