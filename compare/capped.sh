#!/bin/bash
# run under a hard memory cap that includes the disk cache; report the cgroup's own peak, keep the exit code
# without this, the C library holds on to 60-80 MB of big buffers after they are freed
export MALLOC_MMAP_THRESHOLD_=131072
MAX=$1; shift
systemd-run --user --scope -q -p MemoryMax=$MAX -p MemorySwapMax=0 bash -c '"$@"; r=$?; g=/sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup); echo "cap '$MAX', cgroup peak $(cat $g/memory.peak), oom kills $(awk "/oom_kill /{print \$2}" $g/memory.events), exit $r"; exit $r' _ "$@"
