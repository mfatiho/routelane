#!/bin/sh
# Real quota stop with the installed package, its user daemon and real
# downloads. ONLY for an authorized disposable VM: it installs the package,
# adds two test connections and a Polkit rule, and deletes the RouteLane
# settings and usage records of the user "ubuntu".
# Usage: ROUTELANE_DISPOSABLE_VM=$(hostname) sh quota_stop_acceptance.sh /path/PKG.deb
set -eu
[ "$(id -u)" = 0 ]
[ "${ROUTELANE_DISPOSABLE_VM:-}" = "$(hostname)" ] || exit 2
DEB=$1; TOK=$(od -An -N3 -tx1 /dev/urandom | tr -d ' \n'); A=rl${TOK}a; B=rl${TOK}b
LOGS=$(mktemp -d /tmp/routelane-test-quota.XXXXXX); PIDS=""; RULE=/etc/polkit-1/rules.d/49-rltest.rules
T1=198.51.100.50; T2=198.51.100.51; MB=1000000
say() { echo "EVIDENCE: $*"; }
fail() { echo "FAIL: $*"; u routelanectl status; nft list chain inet routelane quota_stop; journalctl --no-pager -n 30 -o cat _UID=1000; exit 1; }
allow() { cat > $RULE <<'R'
polkit.addRule(function(a,s){ if (a.id=="io.github.routelane.apply" && s.user=="ubuntu") return polkit.Result.YES; });
R
sleep 1; }
teardown() {
    set +e; allow; u routelanectl deactivate >/dev/null 2>&1; rm -f $RULE
    u systemctl --user stop routelane-daemon; loginctl disable-linger ubuntu
    for p in $PIDS; do kill "$p" 2>/dev/null; done
    for l in a b; do ip link del "rl$TOK$l" 2>/dev/null; ip netns del "routelane-test-$TOK-$l" 2>/dev/null; done
    systemctl stop routelane-helper 2>/dev/null; rm -rf /run/routelane "$LOGS"
    DEBIAN_FRONTEND=noninteractive apt-get remove -y routelane >/dev/null 2>&1
    echo "TEARDOWN: namespaces=$(ip netns list | grep -c "$TOK") links=$(ip -o link | grep -c "rl$TOK")"
}
u() { sudo -u ubuntu env XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus "$@"; }
trap teardown EXIT
DEBIAN_FRONTEND=noninteractive apt-get install -y "$DEB" >/tmp/routelane-apt.log 2>&1 || { tail /tmp/routelane-apt.log; exit 1; }
# Endless download on both connections, 100 Mbit/s, logging who came.
cat > "$LOGS/serve.py" <<'P'
import socketserver,sys
class H(socketserver.BaseRequestHandler):
    def handle(self):
        open(sys.argv[1],"a").write(self.server.server_address[0]+"\n")
        first=self.request.recv(4096); self.request.sendall(b"HTTP/1.0 200 OK\r\n\r\n")
        if b"/small" in first: self.request.sendall(b"ok"); return
        try:
            while True: self.request.sendall(b"x"*65536)
        except OSError: pass
class S(socketserver.ThreadingTCPServer): allow_reuse_address=True; daemon_threads=True
S((sys.argv[2],80),H).serve_forever()
P
chmod -R a+rX "$LOGS"
connection() {
    ns=routelane-test-$TOK-$1; ip netns add "$ns"; ip link add "$2" type veth peer name "${2}p"; ip link set "${2}p" netns "$ns"
    ip addr add "10.77.$3.2/24" dev "$2"; ip link set "$2" up
    ip -n "$ns" addr add "10.77.$3.1/24" dev "${2}p"; ip -n "$ns" link set "${2}p" up; ip -n "$ns" link set lo up
    ip netns exec "$ns" tc qdisc add dev "${2}p" root tbf rate 100mbit burst 64kb latency 100ms
    ip route add default via "10.77.$3.1" dev "$2" metric "500$3"; : > "$LOGS/$1"
    for t in $T1 $T2 ; do ip -n "$ns" addr add $t/32 dev lo; ip netns exec "$ns" python3 "$LOGS/serve.py" "$LOGS/$1" $t & PIDS="$PIDS $!"; done
}
connection a "$A" 1; connection b "$B" 2; sleep 1
rm -rf /home/ubuntu/.local/state/routelane /home/ubuntu/.config/routelane
allow; loginctl enable-linger ubuntu; sleep 2
u systemctl --user daemon-reload; u systemctl --user start routelane-daemon; sleep 1
python3 - "$A" "$B" "$T1" > /home/ubuntu/profile.json <<'P'
import json,sys
a,b,site=sys.argv[1:]
lane=lambda i,n:{"id":i,"name":i,"interface":n,"fallback_lane":None,"failure_policy":"Direct"}
print(json.dumps({"schema_version":4,"language":"tr","profiles":[{"id":"p","name":"P","enabled":False,"lanes":[lane("lane-a",a),lane("lane-b",b)],
 "rules":[{"id":"site","enabled":True,"priority":1,"source":"Any","target":{"Ip":site},"action":{"Route":"lane-b"}}],
 "routing":{"unmatched_traffic":"PreserveSystem","primary":{"Lane":"lane-a"},"backups":["lane-b"],"automatic_failover":True,"quota_stop":["lane-b"]}}]}))
P
chown ubuntu /home/ubuntu/profile.json; chmod 600 /home/ubuntu/profile.json
cat > /home/ubuntu/ipc.py <<'P'
import json,socket,struct,sys
s=socket.socket(socket.AF_UNIX); s.connect("/run/user/1000/routelane/routelane.sock")
b=json.dumps({"protocol_version":5,"request_id":"t","request":json.loads(sys.argv[1])}).encode(); s.sendall(struct.pack(">I",len(b))+b)
f=s.makefile("rb"); r=json.loads(f.read(struct.unpack(">I",f.read(4))[0])); print(json.dumps(r.get("result") or r))
sys.exit(1 if r.get("error") else 0)
P
quota() { # limit_mb [extra json]
    u python3 /home/ubuntu/ipc.py '{"method":"SetQuota","parameters":{"lane_id":"lane-b","quota":{"enabled":true,"limit_bytes":'"$(($1*MB))"',"reset_day":1,"warn_percent":80'"${2:-}"'}}}' > "$LOGS/ipc" || { cat "$LOGS/ipc"; fail quota; }; }
used() { u python3 /home/ubuntu/ipc.py '{"method":"GetUsage","parameters":{"fast_lane":null}}' | python3 -c 'import json,sys
def f(o):
    if isinstance(o,dict):
        if o.get("lane_id")=="lane-b" and o.get("quota"): return o["quota"]
        o=list(o.values())
    if isinstance(o,list):
        for v in o:
            r=f(v)
            if r: return r
q=f(json.load(sys.stdin)); print(q["used_bytes"],q["period_start"])'; }
is_stopped() { u routelanectl status | grep -q '^quota_stop stopped=lane-b$'; }
wait_stop() { n=0; until is_stopped; do n=$((n+1)); [ $n -lt 150 ] || fail "not stopped: $(used)"; sleep 0.2; done; }
wait_open() { n=0; while is_stopped; do n=$((n+1)); [ $n -lt 75 ] || fail "not opened"; sleep 0.2; done; }
bytes() { echo $(( $(cat /sys/class/net/$B/statistics/rx_bytes) + $(cat /sys/class/net/$B/statistics/tx_bytes) )); }
small() { curl -s -m 4 "http://$1/small" || true; }

u routelanectl apply-profile /home/ubuntu/profile.json 2>"$LOGS/refused" && fail "no acknowledgement asked"
grep -q 'quota stop' "$LOGS/refused" || fail "stop not disclosed"; say "without acknowledgement nothing is applied, and the stop is disclosed"
u routelanectl apply-profile /home/ubuntu/profile.json --acknowledge-routing-impact || fail apply
quota 200
rm -f $RULE; sleep 1; say "Polkit permission withdrawn: from here every change is without a prompt"
[ "$(small $T1)" = ok ] || fail "site before the stop"; [ "$(cat "$LOGS/a")" = "" ] || fail "wrong connection"
START=$(bytes); U0=$(used | cut -d' ' -f1)
curl -s -o /dev/null -m 60 "http://$T1/big" & CURL=$!
curl -s -o /dev/null -m 60 --interface $B "http://$T2/big" & CURL2=$!
wait_stop; AT=$(bytes); sleep 1; X=$(bytes); sleep 5; Y=$(bytes); TX=$(cat /sys/class/net/$B/statistics/tx_packets)
kill $CURL $CURL2 2>/dev/null || true; wait $CURL $CURL2 2>/dev/null || true
say "stop point 190 MB, quota 200 MB; interface at stop $(( (AT-START+U0)/MB )) MB, 6 s later $(( (Y-START+U0)/MB )) MB; last 5 s: $((Y-X)) bytes; daemon: $(used)"
[ $((Y-START+U0)) -lt $((200*MB)) ] || echo "NOTE: passed the full quota"
nft list chain inet routelane quota_stop
[ "$(small $T1)" = "" ] || fail "ruled traffic after the stop"
[ "$(curl -s -m 4 --interface $B http://$T2/small || true)" = "" ] || fail "unruled traffic after the stop"
[ ! -s "$LOGS/a" ] || fail "something moved to the other connection"
[ "$(cat /sys/class/net/$B/statistics/tx_packets)" -le $((TX+4)) ] || fail "packets left"
ping -c1 -W2 -I $B 10.77.2.1 >/dev/null || fail "own network unreachable"
[ "$(curl -s -m 4 --interface $A http://$T2/small || true)" = ok ] || fail "the other connection"; grep -q $T2 "$LOGS/a" || fail "other connection unused"; : > "$LOGS/a"
say "ruled and unruled traffic stopped, nothing moved; own network and the other connection work"
u routelanectl explain $T1 | grep 'stopped' || fail explain
P1=$(systemctl show -p MainPID --value routelane-helper); kill -9 "$P1"; sleep 3
[ "$(small $T1)" = "" ] || fail "opened by a helper crash"; is_stopped || fail "stop forgotten by the helper"
u systemctl --user restart routelane-daemon; sleep 3; is_stopped || fail "stop forgotten by the daemon"; [ "$(small $T1)" = "" ] || fail "opened by a daemon restart"
say "the stop survives kill -9 of the helper and a daemon restart"
t=$(date +%s%N); quota 400; wait_open; say "raised quota opened it after $(( ($(date +%s%N)-t)/1000000 )) ms"; [ "$(small $T1)" = ok ] || fail "closed after raising"
t=$(date +%s%N); quota 200; wait_stop; say "lowered quota stopped it after $(( ($(date +%s%N)-t)/1000000 )) ms"; [ "$(small $T1)" = "" ] || fail "open"
quota 200 ',"use_anyway":"'"$(used | cut -d' ' -f2)"'"'; wait_open; [ "$(small $T1)" = ok ] || fail "use anyway"; say "use anyway opened it"
u python3 /home/ubuntu/ipc.py '{"method":"ListEvents","parameters":{"category":"Quota"}}' > "$LOGS/events"; cp "$LOGS/events" /home/ubuntu/events-now
sleep 2; u python3 /home/ubuntu/ipc.py '{"method":"ListEvents","parameters":{"category":"Quota"}}' > "$LOGS/events"
python3 - /home/ubuntu/events-now "$LOGS/events" <<'P'
import json,re,sys
for f in sys.argv[1:]: print("events:",re.findall(r'Quota[A-Z][a-z]+|(?<="at_unix_ms": )\d+',open(f).read()))
P
[ "$(grep -o QuotaReopened "$LOGS/events" | wc -l)" = 2 ] || fail "a reopening is missing in Events"
u routelanectl deactivate && fail "deactivated without permission"
quota 200; wait_stop; allow; u routelanectl deactivate; [ "$(curl -s -m 4 --interface $B http://$T1/small)" = ok ] || fail "closed after deactivation"
nft list table inet routelane >/dev/null 2>&1 && fail "table left"; say "deactivation needs permission, opens the connection and removes the table"
journalctl --no-pager -o cat _UID=1000 -t routelane-daemon | grep -i stop || true
echo "RESULT: PASS"
