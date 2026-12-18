#!/bin/zsh
# Builds Radio and installs it on the iPhone connected to this Mac, signed with
# the free personal team of the Apple ID added in Xcode > Settings > Accounts.
# Run again every 7 days (free signing expires) or after code changes.
set -u
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
cd "$(dirname "$0")"

TEAM=$(defaults export com.apple.dt.Xcode - 2>/dev/null | python3 -c '
import plistlib, sys
d = plistlib.loads(sys.stdin.buffer.read())
teams = [t for v in d.get("IDEProvisioningTeamByIdentifier", {}).values() for t in v]
teams.sort(key=lambda t: not t.get("isFreeProvisioningTeam", False))
print(teams[0]["teamID"] if teams else "")')
[ -z "$TEAM" ] && { echo "NO_TEAM: add your Apple ID in Xcode > Settings > Accounts"; exit 2; }

xcrun devicectl list devices --json-output /tmp/radio-devices.json >/dev/null 2>&1
DEV=$(python3 -c '
import json
d = json.load(open("/tmp/radio-devices.json"))["result"]["devices"]
ph = [x for x in d if x.get("hardwareProperties", {}).get("platform") == "iOS"]
ph.sort(key=lambda x: x.get("connectionProperties", {}).get("transportType") != "wired")
print(ph[0]["hardwareProperties"]["udid"] if ph else "")' 2>/dev/null)
[ -z "$DEV" ] && { echo "NO_DEVICE: connect the iPhone with a cable, unlock it and tap Trust"; exit 3; }
echo "team=$TEAM device=$DEV"

xcodebuild -project Radio.xcodeproj -scheme Radio -configuration Release \
  -destination "id=$DEV" -derivedDataPath /tmp/radio-dd-device \
  -allowProvisioningUpdates DEVELOPMENT_TEAM="$TEAM" CODE_SIGN_STYLE=Automatic \
  build > /tmp/radio-device-build.log 2>&1
rc=$?
grep -E "error:|BUILD (SUCCEEDED|FAILED)" /tmp/radio-device-build.log | sort -u | head -20
[ $rc -ne 0 ] && exit 4

APP=/tmp/radio-dd-device/Build/Products/Release-iphoneos/Radio.app
xcrun devicectl device install app --device "$DEV" "$APP" 2>&1 | tail -4 || exit 5
xcrun devicectl device process launch --device "$DEV" com.tamertatlici.radio 2>&1 | tail -3
echo DONE
