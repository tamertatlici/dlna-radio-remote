#!/bin/zsh
# Plays a test station in the simulator (muted) and prints the player's log.
# Usage: sim-test.sh '<station JSON>' <seconds> [eq]
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
SIM=B32C1081-2D29-4E21-961B-D45DB6528F35
xcrun simctl terminate $SIM com.tamertatlici.radio >/dev/null 2>&1
start=$(date "+%Y-%m-%d %H:%M:%S")
export SIMCTL_CHILD_DEBUG_STATION="$1" SIMCTL_CHILD_DEBUG_MUTE=1
[ "${3:-}" = eq ] && export SIMCTL_CHILD_DEBUG_EQ=1
xcrun simctl launch $SIM com.tamertatlici.radio >/dev/null
sleep "$2"
xcrun simctl spawn $SIM log show --start "$start" --style compact --info \
  --predicate 'subsystem == "com.tamertatlici.radio"' 2>/dev/null | grep -v "^Timestamp" | sed -E 's/^[0-9-]+ ([0-9:.]+) .*\] /\1 /'
xcrun simctl terminate $SIM com.tamertatlici.radio >/dev/null 2>&1
