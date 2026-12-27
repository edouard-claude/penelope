#!/bin/sh
# Répertoire temporaire du test uniquement. Identité de création absente en production.
set -eu
umask 077
src=$(dirname "$0")
sh "$src/pki.sh" ca
for name in server mac vps gateway init unknown; do
    sh "$src/pki.sh" request "$name"
    sh "$src/pki.sh" sign "$name" test.invalid
done
cp clients.crt ca.crt
sed -e "s|/etc/nats/tls|$PWD|g" -e "s|/data|$PWD/js|g" \
    -e "s/0.0.0.0:4222/127.0.0.1:$1/" \
    -e '/users: \[/a\
    { user: "init@penelope.invalid", permissions: {publish: ["$JS.API.STREAM.INFO.PENELOPE_SYNC_V1", "$JS.API.STREAM.CREATE.PENELOPE_SYNC_V1"], subscribe: ["_INBOX.init.>"]} }
' "$src/nats.conf" > test.conf
nats-server -t -c test.conf
