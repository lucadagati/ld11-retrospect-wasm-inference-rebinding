#!/bin/bash
# WiFi telemetry during a run: one JSON line per board every <interval> seconds, appended to
# data/wifi_<tag>.jsonl. Fields: signal (dBm) and link quality from /proc/net/wireless (always present),
# tx/rx bitrate, tx retries/failures and beacon signal from `iw` when the board has it (the Pi has no iw),
# and the interface counters from sysfs. One ssh session per board; stop with Ctrl-C or by killing the script.
#
# usage: wifi_probe.sh <tag> <interval_s> <host...>
set -uo pipefail
cd "$(dirname "$0")/.."
tag=${1:?tag}; iv=${2:?interval_s}; shift 2
out=data/wifi_$tag.jsonl
mkdir -p data
# Remote loop in POSIX sh + awk: works on Ubuntu (Pi, VF2) and Mendel (Coral).
read -r -d '' REMOTE <<'EOF'
IF=$(awk 'NR>2{sub(":","",$1); print $1; exit}' /proc/net/wireless)
[ -z "$IF" ] && { echo '{"error":"no wireless interface"}'; exit 0; }
IW=$(command -v iw || ls /usr/sbin/iw /sbin/iw 2>/dev/null | head -1)
H=$(hostname)
while :; do
  T=$(date +%s.%N)
  P=$(awk -v i="$IF:" '$1==i{gsub("\\.","",$3); gsub("\\.","",$4); print $3, $4, $9}' /proc/net/wireless)
  [ -n "$P" ] || P="null null null"
  S=/sys/class/net/$IF/statistics
  rd() { cat "$1" 2>/dev/null || echo null; }   # adapter gone for a moment (USB reset): null, keep the row valid JSON
  C="$(rd $S/tx_packets) $(rd $S/rx_packets) $(rd $S/tx_errors) $(rd $S/tx_dropped)"
  if [ -n "$IW" ]; then
    D=$( { $IW dev $IF station dump; $IW dev $IF link; } 2>/dev/null | awk '
      function num(s){sub(/^[^:]*:[ \t]*/,"",s); split(s,a," "); return a[1]}
      /tx retries:/{r=num($0)} /tx failed:/{f=num($0)} /tx bitrate:/{if(tb=="")tb=num($0)} /rx bitrate:/{if(rb=="")rb=num($0)}
      /beacon signal avg:/{bs=num($0)} /^[ \t]*signal:/{if(sg=="")sg=num($0)}
      END{if(bs=="")bs=sg; printf "%s %s %s %s %s", (r==""?"null":r), (f==""?"null":f), (tb==""?"null":tb), (rb==""?"null":rb), (bs==""?"null":bs)}')
  else D="null null null null null"; fi
  echo "$T $H $IF $P $C $D" | awk '{for(i=4;i<=15;i++) if($i=="") $i="null"; printf "{\"t\":%s,\"host\":\"%s\",\"if\":\"%s\",\"quality\":%s,\"signal_dbm\":%s,\"proc_retry\":%s,\"tx_packets\":%s,\"rx_packets\":%s,\"tx_errors\":%s,\"tx_dropped\":%s,\"iw_tx_retries\":%s,\"iw_tx_failed\":%s,\"tx_mbps\":%s,\"rx_mbps\":%s,\"beacon_dbm\":%s}\n",$1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15}' || exit 0   # controller side gone (closed pipe): stop, do not linger
  sleep IVAL
done
EOF
pids=()
for h in "$@"; do
  ssh -o ConnectTimeout=8 -o ServerAliveInterval=10 "$h" "${REMOTE//IVAL/$iv}" >> "$out" &
  pids+=($!)
done
trap 'kill "${pids[@]}" 2>/dev/null' INT TERM EXIT
echo "wifi telemetry -> $out (hosts: $*)" >&2
wait
