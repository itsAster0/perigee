#!/bin/sh
# Run from the repository root under mise. Keep this binding set separate from Cards.
set -eu
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
export CXX_aarch64_linux_android="$(echo "$ANDROID_HOME"/ndk/28.2.13676358/toolchains/llvm/prebuilt/*/bin)/aarch64-linux-android28-clang++"
export CXXSTDLIB_aarch64_linux_android=c++_static
(cd tests/native-host/bridge && boltffi pack android --release --deny-skipped)
dir=build/jobs-fixture
# An incremental build keeps the old native library.
rm -rf "$dir/build"
mkdir -p "$dir/android"
cp -RL android/perigee-api android/perigee-view android/perigee-background android/perigee-notifications \
    android/perigee-push "$dir/android/"
mkdir -p "$dir/jobs"
cp -R tests/native-host/android/. "$dir/jobs/"
for host in HostBackground HostNotifications HostPush HostSockets; do
    cp "android/perigee-boltffi/optional/$host.kt" "$dir/jobs/src/"
done
cat > "$dir/project.yaml" <<'YAML'
modules:
  - android/perigee-api
  - android/perigee-background
  - android/perigee-notifications
  - android/perigee-push
  - android/perigee-view
  - jobs
YAML
kotlin build --project-dir="$dir" -m jobs
