#!/bin/bash
# A small network inside this computer: devices a, b and c, each with a network stack of its own, on one switch.
# Needs no administrator rights and touches nothing outside. Usage: scripts/lab.sh [test…]; without a name, all run side by side.
#   scripts/lab.sh bench    measures instead
set -u
BIN=${BIN:-$(dirname "$(realpath "$0")")/../target/release/aether-share}
ALL="discovery broadcast lossy unplug reroute kill trust"
if [ "${LAB_INSIDE:-}" != 1 ]; then
    [ -x "$BIN" ] || { echo "Build first: cargo build --release"; exit 2; }
    BIN=$(realpath "$BIN"); export BIN; out=$(mktemp -d); bad=0; pids=()
    names=${*:-$ALL}
    for t in $names; do LAB_INSIDE=1 unshare -Urnm --kill-child --pid --fork --mount-proc "$0" "$t" >"$out/$t" 2>&1 & pids+=($!); done
    for t in $names; do if wait "${pids[0]}"; then echo "ok    $t"; [ "$t" = bench ] && cat "$out/$t"; else echo "FAIL  $t"; sed 's/^/      /' "$out/$t"; bad=1; fi; pids=("${pids[@]:1}"); done
    rm -rf "$out"; exit $bad
fi

mount -t tmpfs none /run; W=$(mktemp -d "${LAB_DIR:-/tmp}/aether-lab.XXXX"); trap 'rm -rf "$W"' EXIT
ip link set lo up; ip link add br0 type bridge mcast_snooping 0; ip link set br0 up
for n in a b c; do
    ip netns add $n; ip link add v$n type veth peer name eth0 netns $n; ip link set v$n master br0 up
    ip -n $n link set lo up; ip -n $n link set eth0 up
    ip -n $n addr add 10.77.0.$(printf %d "'$n")/24 brd + dev eth0; ip -n $n route add default dev eth0
    mkdir -p "$W/$n/in"
    echo "{\"name\":\"$n\",\"downloads\":\"$W/$n/in\",\"retry_for\":40}" > "$W/$n/config.json"
done
at() { local n=$1; shift; ip netns exec "$n" "$BIN" --data "$W/$n" "$@"; }
die() { echo "$*"; for f in "$W"/*.log; do echo "-- $f"; tail -5 "$f"; done; exit 1; }
rx() { at b receive --accept-all "$@" > "$W/b.log" 2>&1 & RX=$!; sleep 1; }
until_partial() { for _ in $(seq 200); do [ "$(du -sb "$W/b/in" | cut -f1)" -gt "$1" ] && return; sleep .1; done; die "nothing arrived"; }
same() { cmp "$W/$1" "$W/b/in/$1" || die "$1 differs"; [ ! -e "$W/b/in/.aether-partial" ] || die "partial files are left"; }
file() { head -c "$2" /dev/urandom > "$W/$1"; }
slow() { at a config limit "$1" >/dev/null; }

case $1 in
discovery) # nobody is told an address
    rx; at c receive --accept-all > "$W/c.log" & sleep 1
    at a devices | tee "$W/found" ; grep -q '^b .*10.77.0.98' "$W/found" && grep -q '^c ' "$W/found" || die "not found"
    file f 3000000; at a send b "$W/f" || die send; same f ;;
broadcast) # a network that drops multicast
    for n in a b c; do ip netns exec $n nft 'add table inet t; add chain inet t o { type filter hook output priority 0; }; add rule inet t o udp dport 5353 drop' || die nft; done
    rx; at a devices | tee "$W/found"; grep -q '^b ' "$W/found" || die "not found"
    file f 100000; at a send 10.77.0.98 "$W/f" || die send; same f ;;
lossy) # weak Wi-Fi: 3% loss, 40 ms with jitter, 100 Mbit/s
    for n in a b; do tc -n $n qdisc add dev eth0 root netem loss 3% delay 20ms 5ms rate 100mbit || die netem; done
    rx; file f 20000000; at a send b "$W/f" || die send; same f ;;
unplug) # the cable is out for longer than the connection lives
    slow 10000000; rx; file f 60000000; at a send b "$W/f" > "$W/a.log" & S=$!
    until_partial 15000000; ip link set vb down; sleep 20; grep -q reconnecting "$W/a.log" || die "did not notice"; ip link set vb up
    wait $S || die send; cat "$W/a.log"; grep -q 'from before' "$W/a.log" || die "started again from zero"; same f ;;
reroute) # b gets another address in the middle of it, as when changing networks
    slow 10000000; rx; file f 60000000; at a send b "$W/f" > "$W/a.log" & S=$!
    until_partial 15000000; ip -n b addr add 10.77.0.198/24 brd + dev eth0; ip -n b addr del 10.77.0.98/24 dev eth0; ip -n b addr show eth0 | grep -q 198 || ip -n b addr add 10.77.0.198/24 brd + dev eth0; ip -n b route replace default dev eth0
    wait $S || die send; cat "$W/a.log"; same f ;;
kill) # both programs die without warning, one after the other
    slow 10000000; rx; file f 60000000; at a send b "$W/f" > "$W/a.log" & S=$!
    until_partial 15000000; pkill -KILL -f -- "--data $W/b" ; sleep 1; rx; until_partial 25000000
    pkill -KILL -f -- "--data $W/a"; wait $S; sleep 1
    at a send b "$W/f" > "$W/a2.log" || die send; cat "$W/a2.log"; grep -q 'from before' "$W/a2.log" || die "started again from zero"; same f ;;
trust) # without --accept-all and without a person nothing gets in; after pairing with a code from b it does
    at b receive > "$W/b.log" 2>&1 & sleep 1; file f 1000; at a send b "$W/f" && die "taken without asking"
    [ -z "$(ls -A "$W/b/in")" ] || die "something arrived"; pkill -f -- "--data $W/b"; sleep 1
    at b pair > "$W/pair.log" & sleep 1; code=$(grep -o 'AETHERSHARE:[A-Z2-7]*' "$W/pair.log"); at a pair "$code" || die pair; at c pair "$code" && die "the code worked twice"; sleep 1
    at b trust a --auto-accept true || die trust; at b receive > "$W/b.log" 2>&1 & sleep 1; at a send b "$W/f" || die send; same f ;;
bench) # LAB_DIR should be on a real disk
    cpu() { awk '{print $14+$15}' "/proc/$1/stat"; }
    try() { # name, path
        rm -rf "$W/b/in"/*; local p c0; p=$(pgrep -f "^$BIN --data $W/b"); c0=$(cpu "$p")
        ip netns exec a "$BIN" --data "$W/a" check b > "$W/check"
        /usr/bin/env bash -c "TIMEFORMAT='%U %S'; time ip netns exec a '$BIN' --data '$W/a' send b '$2' > '$W/send.log'" 2> "$W/time" || die "$1"
        diff -r "$2" "$W/b/in/$(basename "$2")" >/dev/null || die "$1 differs"
        python3 - "$1" "$(du -sb --apparent-size "$2" | cut -f1)" "$(grep -o "in [0-9.]* s" "$W/send.log" | tail -1 | cut -d" " -f2)" "$(tail -1 "$W/time")" $(($(cpu "$p")-c0)) "$(awk '/VmHWM/{print $2}' "/proc/$p/status")" <<'P'
import sys
n,b,ns,su,rc,hwm=sys.argv[1:]; s=float(ns); b=int(b)
print(f"{n:<34}{b/1e6:>8.0f} MB {s:>7.2f} s {b/1e6/s:>7.0f} MB/s   sender {sum(map(float,su.split())):>6.2f} s cpu, receiver {int(rc)/100:>6.2f} s cpu, {int(hwm)/1024:>4.0f} MB memory at most")
P
    }
    rx; at a devices > /dev/null; file big 2000000000; mkdir "$W/small" "$W/mixed"
    python3 -c "
import os
for i in range(10000): open(f'$W/small/{i}','wb').write(os.urandom(4000))
for i in range(300): open(f'$W/mixed/{i}','wb').write(os.urandom(1000000))"
    try "one 2 GB file" "$W/big"; try "10 000 files of 4 kB" "$W/small"; try "300 files of 1 MB" "$W/mixed"; cat "$W/check"
    for n in a b; do tc -n $n qdisc add dev eth0 root netem rate 1gbit delay 200us; done; rm "$W/big"; file big 500000000; try "1 Gbit/s, 0.4 ms" "$W/big"
    for n in a b; do tc -n $n qdisc replace dev eth0 root netem rate 300mbit delay 30ms limit 5000; done; truncate -s 200000000 "$W/big"; try "300 Mbit/s, 60 ms" "$W/big" ;;
esac
