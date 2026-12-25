#!/bin/sh
# Real systemd-resolved acceptance for `routing.rule_dns`
# (docs/superpowers/specs/2026-12-25-rule-dns-design.md). ONLY for an
# authorized disposable VM: it installs the package and changes the VM's own
# runtime DNS settings on two interfaces that it creates.
# Usage: ROUTELANE_DISPOSABLE_VM=$(hostname) sh rule_dns_acceptance.sh PKG.deb
set -eu
[ "$(id -u)" = 0 ]
[ "${ROUTELANE_DISPOSABLE_VM:-}" = "$(hostname)" ] || { echo "refusing: set ROUTELANE_DISPOSABLE_VM to this disposable VM hostname" >&2; exit 2; }
grep -q '^nameserver 127\.0\.0\.53' /etc/resolv.conf || { echo "NOT VERIFIED: programs do not use systemd-resolved here" >&2; exit 77; }
DEB=$1
TOK=$(od -An -N3 -tx1 /dev/urandom | tr -d ' \n')
A=rl${TOK}a; B=rl${TOK}b
LOGS=$(mktemp -d /tmp/routelane-test-dns.XXXXXX)
BUS="busctl --system --json=short call io.github.routelane.Helper /io/github/routelane/Helper io.github.routelane.Helper2"
SITE=site.rl$TOK.example
OTHER=other.rl$TOK.example
CORP=wiki.corp.rl$TOK.example
PIDS=""
say() { echo "EVIDENCE: $*"; }
fail() { echo "FAIL: $*"; exit 1; }
teardown() {
    set +e
    $BUS Cleanup >/dev/null 2>&1
    for pid in $PIDS; do kill "$pid" 2>/dev/null; done
    for lane in a b; do ip link del "rl$TOK$lane" 2>/dev/null; ip netns del "routelane-test-$TOK-$lane" 2>/dev/null; done
    systemctl stop routelane-helper.service 2>/dev/null
    rm -rf /run/routelane "$LOGS"
    DEBIAN_FRONTEND=noninteractive apt-get remove -y routelane >/dev/null 2>&1
    echo "TEARDOWN: namespaces=$(ip netns list | grep -c "$TOK") links=$(ip -o link | grep -c "rl$TOK")"
}
trap teardown EXIT
DEBIAN_FRONTEND=noninteractive apt-get install -y "$DEB" >/tmp/routelane-apt.log 2>&1 || { tail /tmp/routelane-apt.log; fail "package install"; }

# Two connections, each with its own DNS server that logs what it is asked.
SERVER='import socket,sys
s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.bind((sys.argv[1],53))
while True:
    q,peer=s.recvfrom(4096); i=12; name=[]
    while q[i]: name.append(q[i+1:i+1+q[i]].decode()); i+=q[i]+1
    end=i+5; kind=int.from_bytes(q[i+1:i+3],"big")
    print(".".join(name).lower(),file=open(sys.argv[2],"a"),flush=True)
    a=b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x01\x00\x04"+socket.inet_aton(sys.argv[3]) if kind==1 else b""
    s.sendto(q[:2]+b"\x81\x80\x00\x01"+(b"\x00\x01" if a else b"\x00\x00")+b"\x00"*4+q[12:end]+a,peer)'
connection() { # lane interface network answer
    ns=routelane-test-$TOK-$1
    ip netns add "$ns"; ip link add "$2" type veth peer name "${2}p"
    ip link set "${2}p" netns "$ns"
    ip addr add "10.77.$3.2/24" dev "$2"; ip link set "$2" up
    ip -n "$ns" addr add "10.77.$3.1/24" dev "${2}p"; ip -n "$ns" link set "${2}p" up; ip -n "$ns" link set lo up
    ip route add default via "10.77.$3.1" dev "$2" metric "500$3"
    : > "$LOGS/$1"
    ip netns exec "$ns" python3 -c "$SERVER" "10.77.$3.1" "$LOGS/$1" "$4" & PIDS="$PIDS $!"
    resolvectl dns "$2" "10.77.$3.1"; resolvectl default-route "$2" yes
}
connection a "$A" 1 198.51.100.1
connection b "$B" 2 198.51.100.2
resolvectl domain "$A" "corp.rl$TOK.example"
sleep 2
ask() { : > "$LOGS/a"; : > "$LOGS/b"; resolvectl flush-caches; getent ahostsv4 "$1" >/dev/null || true; sleep 0.3; }
asked() { grep -qx "$2" "$LOGS/$1"; }
domains() { resolvectl domain "$1" | sed 's/.*: *//' | tr ' ' '\n' | sort | tr '\n' ' '; }
ask "$SITE"
asked a "$SITE" && asked b "$SITE" || fail "both connections should be asked without the feature"
BEFORE_A=$(domains "$A"); BEFORE_B=$(domains "$B")

activation() { # generation mode
    python3 - "$A" "$B" "$SITE" "$CORP" "$1" "$2" <<'PY'
import json,sys
a,b,site,corp,generation,mode=sys.argv[1:]
lane=lambda i,n:{"id":i,"name":i,"interface":n,"fallback_lane":None,"failure_policy":"Block"}
rule=lambda i,p,n:{"id":i,"enabled":True,"priority":p,"source":"Any","target":{"Domain":n},"action":{"Route":"lane-b"}}
print(json.dumps({"protocol_version":3,"profile":{"id":"dns","name":"DNS","enabled":True,
  "lanes":[lane("lane-a",a),lane("lane-b",b)],"rules":[rule("site",1,site),rule("corp",2,corp)],
  "routing":{"unmatched_traffic":mode,"primary":{"Lane":"lane-a"},"backups":[],"automatic_failover":True,"rule_dns":True}},
  "resolutions":{"rules":{"site":["198.51.100.2/32"],"corp":["198.51.100.3/32"]}},"expected_generation":int(generation)}))
PY
}
status() { python3 -c 'import json,sys
d=json.loads(json.loads(sys.stdin.read())["data"][0]); print(json.dumps((d.get("status") or d["runtime"])["rule_dns"],sort_keys=True))'; }
EXPECTED="{\"uncovered\": [{\"name\": \"$CORP\", \"reason\": \"LocalName\"}]}"
GENERATION=0
for MODE in PreserveSystem UsePrimary; do
    ARMED=$($BUS ActivateRuntime s "$(activation $GENERATION $MODE)") || fail "activation in $MODE"
    GENERATION=$((GENERATION + 1))
    [ "$(echo "$ARMED" | status)" = "$EXPECTED" ] || fail "$MODE status: $ARMED"
    ask "$SITE"
    asked b "$SITE" || fail "$MODE: the rule's connection was not asked"
    asked a "$SITE" && fail "$MODE: the other connection saw the name"
    ask "$CORP"
    asked a "$CORP" || fail "$MODE: the company's DNS was not asked for its own name"
    asked b "$CORP" && fail "$MODE: an internal name left the company's connection"
    ask "$OTHER"
    asked a "$OTHER" && asked b "$OTHER" || fail "$MODE: a connection stopped serving other names"
    say "$MODE: only the rule's connection was asked for the site; other names are unchanged"
done

# A network manager rewrites the connection's settings.
resolvectl domain "$B" ""
SECONDS_LOST=0
until resolvectl domain "$B" | grep -q "$SITE"; do
    SECONDS_LOST=$((SECONDS_LOST + 1)); [ $SECONDS_LOST -le 65 ] || fail "lost names were not added again"; sleep 1
done
say "names removed by another program came back after about $SECONDS_LOST s"

kill -9 "$(systemctl show -p MainPID --value routelane-helper.service)"
sleep 3
[ "$($BUS Inspect | status)" = "$EXPECTED" ] || fail "a restarted helper lost the names"
$BUS Cleanup >/dev/null || fail "cleanup"
[ "$(domains "$A")" = "$BEFORE_A" ] && [ "$(domains "$B")" = "$BEFORE_B" ] || fail "cleanup left other domains: $(domains "$A") / $(domains "$B")"
[ ! -e /run/routelane/rule-dns.json ] || fail "cleanup left its receipt"
ask "$SITE"
asked a "$SITE" && asked b "$SITE" || fail "DNS is not as before after cleanup"
say "cleanup restored both connections' domains"
echo "RESULT: PASS"
