#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# The local Mattermost test server (docs/testing.md).
#   server.sh pull   download the two images (the only command that downloads anything)
#   server.sh up     start, wait until healthy, seed the first time
#   server.sh test   wipe it, start it again and run the integration tests against it
#   server.sh down   stop it, keeping its data
#   server.sh wipe   stop it and delete its data and passwords (this project only)
set -eu
cd -P "$(dirname "$0")"
umask 077
URL=http://127.0.0.1:18065
# One server per user, whichever checkout starts it: its passwords live with it, not in a checkout.
STATE=$HOME/.matterless-testserver

dc() { docker compose -p matterless-testserver -f compose.yaml ${ENVFILE:+--env-file "$ENVFILE"} "$@"; }
mmctl() { dc exec -T mattermost /mattermost/bin/mmctl --local "$@"; }
curl() { command curl --noproxy '*' "$@"; } # never through a proxy (http_proxy, ~/.curlrc): it would see the passwords
random() { openssl rand -hex 12; }
field() { python3 -I -c 'import json,sys; print(json.load(sys.stdin)[sys.argv[1]])' "$1"; }

seed() {
  admin="Aa1!$(random)"; alice="Aa1!$(random)"; bob="Aa1!$(random)"
  mmctl user create --email admin@example.com --username admin --password "$admin" --system-admin
  mmctl user create --email alice@example.com --username alice --password "$alice"
  mmctl user create --email bob@example.com --username bob --password "$bob"
  mmctl team create --name test --display-name Test
  mmctl team users add test admin alice bob
  mmctl channel create --team test --name project --display-name Project
  mmctl channel users add test:project admin alice bob
  # posts need an author, so these go through the API as alice. (mmctl above takes passwords as arguments: random ones for this server only.)
  token=$(printf '{"login_id":"alice","password":"%s"}' "$alice" | curl -fsS -D - -o /dev/null --data-binary @- "$URL/api/v4/users/login" | tr -d '\r' | awk 'tolower($1)=="token:"{print $2}')
  api() { printf 'Authorization: Bearer %s\n' "$token" | curl -fsS -H @- "$@"; }
  channel=$(api "$URL/api/v4/teams/name/test/channels/name/project" | field id)
  for text in "Hello from the test server" "A second message" "@bob a mention"; do
    api -o /dev/null --data-binary "{\"channel_id\":\"$channel\",\"message\":\"$text\"}" "$URL/api/v4/posts"
  done
  printf '{"admin":"%s","alice":"%s","bob":"%s"}\n' "$admin" "$alice" "$bob" > "$STATE/seed.json"
}

case "${1:-}" in
  pull) MMT_DB_PASSWORD=unused dc pull ;;
  up)
    mkdir -p "$STATE"
    [ -f "$STATE/env" ] || printf 'MMT_DB_PASSWORD=%s\n' "$(random)" > "$STATE/env"
    ENVFILE=$STATE/env
    dc up -d --pull never --wait --wait-timeout 900 || { echo "server.sh: did not start. 'server.sh pull' downloads missing images; 'docker compose -p matterless-testserver logs' says more; 'server.sh wipe' starts over." >&2; exit 1; }
    if [ ! -f "$STATE/seed.json" ]; then
      # not `seed || ...`: that would switch `set -e` off inside it
      trap 'echo "server.sh: seeding failed; run server.sh wipe and then up again" >&2' EXIT
      seed
      trap - EXIT
    fi
    # a new server prepares its permission schemes in a job after a minute or more, which every saved setting puts off again; some tests need them
    tries=0
    until [ -n "$(dc exec -T postgres psql -U mmuser -d mattermost -tAc "select 1 from systems where name = 'migration_advanced_permissions_phase_2'")" ]; do
      tries=$((tries + 1))
      [ $tries -lt 120 ] || { echo "server.sh: the server did not finish its permission migration in 10 minutes" >&2; exit 1; }
      sleep 5
    done
    mmctl config set ExperimentalSettings.RestrictSystemAdmin false >/dev/null # left on by a killed run, no administrator could take it back
    mmctl user verify admin alice bob >/dev/null # one test makes the server ask for it (also for a server seeded before)
    echo "server.sh: up at $URL (users admin, alice, bob; passwords in $STATE/seed.json)"
    ;;
  test)
    mkdir -p "$STATE"
    # `test` restarts the one server, which would break a run started from another checkout
    mkdir "$STATE/test.lock" 2>/dev/null || { echo "server.sh: another test run is using the server. If none is (it was killed), remove the stale lock: rmdir '$STATE/test.lock'" >&2; exit 1; }
    trap 'rmdir "$STATE/test.lock"' EXIT
    trap 'exit 130' HUP INT TERM
    # a fresh process each time: see GOGC in compose.yaml (it climbs to 8 GiB within minutes of a run; docs/testing.md)
    # empty: after 10,000 posts the server (free Entry licence) hides the older ones, and users and channels only pile up
    ./server.sh wipe
    ./server.sh up
    cd ../..
    export MATTERLESS_NO_KEYCHAIN=1 # the tests sign in: never the owner's keychain
    cargo build -p latex-helper # one test draws a formula with it
    MATTERLESS_TEST_SERVER=$URL cargo test --bin matterless testserver:: -- --include-ignored --show-output --test-threads=4 # a failed clean-up is only printed
    ;;
  down) MMT_DB_PASSWORD=unused dc down ;;
  wipe) MMT_DB_PASSWORD=unused dc down -v && rm -f "$STATE/env" "$STATE/seed.json" ;;
  *) echo "usage: server.sh pull|up|test|down|wipe" >&2; exit 2 ;;
esac
