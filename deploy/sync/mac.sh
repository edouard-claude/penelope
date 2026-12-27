#!/bin/sh
set -eu
umask 077
cd "$HOME/Library/Application Support/PenelopeSync"
set -a
. ./worker.env
set +a
exec ./penelope-sync "$@"
