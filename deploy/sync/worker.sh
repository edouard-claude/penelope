#!/bin/sh
set -eu
umask 077
set -a
. /run/secrets/sync
set +a
export PENELOPE_SYNC_DB=/state/vps.sqlite PENELOPE_NATS_URL=tls://127.0.0.1:4222
export PENELOPE_NATS_DEVICE=vps PENELOPE_NATS_CA=/run/client/ca.crt
export PENELOPE_NATS_CERT=/run/client/vps.crt PENELOPE_NATS_KEY=/run/client/vps.key
exec /app/penelope-sync "$@"
