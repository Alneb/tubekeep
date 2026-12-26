#!/usr/bin/env bash
# The Android app's APK: bash android/build.sh [--release] [--check]
# Debug unless --release, which signs with the release key, the same every time: TUBEKEEP_KEYSTORE,
# TUBEKEEP_KEYSTORE_PASSWORD, TUBEKEEP_KEY_ALIAS (default: tubekeep). --check also runs the tests and lint.
#   env: ANDROID_HOME (platforms/android-36, build-tools), JAVA_HOME (17 or 21)
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd); cd "$here"
mode=Debug check=()
for a in "$@"; do
  case $a in
    --release) mode=Release ;;
    --check) check=(testDebugUnitTest lintDebug) ;;
    *) echo "unknown option $a" >&2; exit 2 ;;
  esac
done
# The version is the server's, so one release names both.
version=$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version *= *"\(.*\)"/\1/p}' ../Cargo.toml)
[[ -n $version ]] || { echo "no version in Cargo.toml" >&2; exit 1; }
IFS=. read -r major minor patch <<< "${version%%-*}"
code=$((major * 1000000 + minor * 1000 + patch))
if [[ $mode == Release ]]; then
  : "${TUBEKEEP_KEYSTORE:?a release build needs TUBEKEEP_KEYSTORE (the release key, the same every time)}"
  : "${TUBEKEEP_KEYSTORE_PASSWORD:?and TUBEKEEP_KEYSTORE_PASSWORD}"
  [[ -f $TUBEKEEP_KEYSTORE ]] || { echo "no keystore at $TUBEKEEP_KEYSTORE" >&2; exit 1; }
  trap 'rm -f "$here/keystore.properties"' EXIT
  (umask 077; printf 'storeFile=%s\nkeyAlias=%s\npassword=%s\n' "$(realpath "$TUBEKEEP_KEYSTORE")" "${TUBEKEEP_KEY_ALIAS:-tubekeep}" "$TUBEKEEP_KEYSTORE_PASSWORD" > keystore.properties)
fi
./gradlew --no-daemon "${check[@]}" ":app:assemble$mode" -Ptubekeep.version="$version" -Ptubekeep.code="$code"
find app/build/outputs/apk -name '*.apk' -exec ls -lh {} +
