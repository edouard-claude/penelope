#!/bin/sh
# OpenSSL 3. Exécuter dans un répertoire privé en dehors du dépôt.
set -eu
umask 077
key() {
    test ! -e "$1.key"
    openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$1.key"
}
case "$1" in
    ca)
        for ca in clients servers; do
            key "$ca"
            openssl req -new -x509 -sha256 -days 1825 -key "$ca.key" -out "$ca.crt" \
                -subj "/CN=Penelope $ca" -addext basicConstraints=critical,CA:TRUE,pathlen:0 \
                -addext keyUsage=critical,keyCertSign,cRLSign
        done ;;
    request)
        key "$2"
        openssl req -new -key "$2.key" -out "$2.csr" -subj "/CN=$2" ;;
    sign)
        case "$2" in
            server) ca=servers; usage=serverAuth; san="DNS:$3,IP:127.0.0.1" ;;
            ''|*[!a-z0-9-]*) exit 2 ;;
            *) ca=clients; usage=clientAuth; san="email:$2@penelope.invalid" ;;
        esac
        openssl x509 -req -in "$2.csr" -CA "$ca.crt" -CAkey "$ca.key" -days 180 \
            -set_serial "0x$(openssl rand -hex 16)" -sha256 -out "$2.crt" -extfile /dev/stdin <<END
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature
extendedKeyUsage=$usage
subjectAltName=$san
END
        ;;
    *) exit 2 ;;
esac
