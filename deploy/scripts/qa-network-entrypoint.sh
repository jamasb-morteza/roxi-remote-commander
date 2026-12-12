#!/bin/sh
# QA-only loopback adapters. Every Unix socket is mounted individually by
# the trusted fixture operator. No generic destination or forward proxy.
set -eu
role="$1"
shift
relay_tcp() {
    /usr/local/bin/socat "TCP4-LISTEN:$1,bind=127.0.0.1,reuseaddr,fork" "UNIX-CONNECT:$2" &
}
relay_unix() {
    /usr/local/bin/socat "UNIX-LISTEN:/links/in/in.sock,mode=0666,fork" "TCP4:127.0.0.1:$1" &
}
case "$role" in
    roxi_qa_issuer|roxi_qa_gateway|roxi_qa_web|roxi_qa_mcp|roxi_qa_worker|roxi_qa_scheduler|roxi_operational_transport)
        relay_tcp 55440 /links/db/db.sock
        # Wait until local DB adapter is accepting before booting framework.
        for _ in 1 2 3 4 5 6 7 8 9 10; do
            if /usr/local/bin/socat -u OPEN:/dev/null TCP4:127.0.0.1:55440,connect-timeout=1 2>/dev/null; then break; fi
            sleep .1
        done
        case "$role" in
            roxi_qa_issuer) relay_unix 55447;;
            roxi_qa_gateway) relay_unix 55448;;
            roxi_qa_web) relay_unix 55449;;
            roxi_qa_mcp) relay_unix 55446;;
        esac
        ;;
    ingress)
        relay_tcp 55449 /links/web/in.sock
        relay_tcp 55446 /links/mcp/in.sock
        relay_unix 55445
        ;;
    *) exit 2;;
esac
exec "$@"
