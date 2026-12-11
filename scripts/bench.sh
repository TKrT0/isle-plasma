#!/usr/bin/env bash
# Measures the running isle process over a time window: CPU, wakeups (context
# switches across all threads), memory (RSS, PSS, private) and thread count.
#
#   scripts/bench.sh            # 30 s window, leave the desktop idle
#   scripts/bench.sh 20         # custom window in seconds
#   scripts/bench.sh 20 hover   # label the run (e.g. while hovering or expanding)
#
# Budget from ROADMAP.md: at rest isle must stay at 0 % CPU and ~0 wakeups/s.
set -euo pipefail

secs="${1:-30}"
label="${2:-idle}"
pid="$(pgrep -x isle | head -n 1 || true)"
if [[ -z "$pid" ]]; then
    echo "isle is not running (systemctl --user start isle.service)" >&2
    exit 1
fi

clk_tck="$(getconf CLK_TCK)"

cpu_ticks() { awk '{print $14 + $15}' "/proc/$pid/stat"; }
ctx_switches() {
    local total=0 v n
    for status in /proc/"$pid"/task/*/status; do
        v="$(awk '/^voluntary_ctxt_switches/ {print $2}' "$status" 2>/dev/null || echo 0)"
        n="$(awk '/^nonvoluntary_ctxt_switches/ {print $2}' "$status" 2>/dev/null || echo 0)"
        total=$((total + v + n))
    done
    echo "$total"
}
kb() { awk -v key="$1" '$1 == key":" {print $2}' "/proc/$pid/smaps_rollup"; }

t0="$(cpu_ticks)"; c0="$(ctx_switches)"
sleep "$secs"
t1="$(cpu_ticks)"; c1="$(ctx_switches)"

cpu_pct="$(awk -v d="$((t1 - t0))" -v hz="$clk_tck" -v s="$secs" 'BEGIN {printf "%.2f", d / hz / s * 100}')"
wakeups="$(awk -v d="$((c1 - c0))" -v s="$secs" 'BEGIN {printf "%.1f", d / s}')"
rss="$(kb Rss)"; pss="$(kb Pss)"
private=$(( $(kb Private_Clean) + $(kb Private_Dirty) ))
threads="$(ls "/proc/$pid/task" | wc -l)"
bin_size="$(stat -c %s "$(readlink -f "/proc/$pid/exe")" 2>/dev/null || echo 0)"

mb() { awk -v k="$1" 'BEGIN {printf "%.1f MB", k / 1024}'; }
printf 'isle %s (pid %s, %ss window)\n' "$label" "$pid" "$secs"
printf '  CPU        %s %%\n' "$cpu_pct"
printf '  Wakeups    %s /s\n' "$wakeups"
printf '  RSS        %s\n' "$(mb "$rss")"
printf '  PSS        %s\n' "$(mb "$pss")"
printf '  Private    %s\n' "$(mb "$private")"
printf '  Anonymous  %s\n' "$(mb "$(kb Anonymous)")"
printf '  Threads    %s\n' "$threads"
printf '  Binary     %s\n' "$(mb $((bin_size / 1024)))"
