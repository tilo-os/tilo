#!/bin/bash
# Disk-image fixtures use fake loop devices. Forward every other invocation unchanged.
args=("$@")
if [[ ${1:-} == -I ]]; then shift; fi
if [[ ${1:-} == -u ]]; then shift; fi
case "${1:-}" in
  */check-composefs-verity.py|*/check-disk-sectors.py) exit 0 ;;
  */hold-loop-partition-nodes.py)
    printf 'READY\n'
    read -r release
    [[ $release == release ]]
    ;;
  *) exec "$TILO_TEST_REAL_PYTHON" "${args[@]}" ;;
esac
