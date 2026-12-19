#!/bin/sh
# run.sh build            builds the library and the signed release APK, and archives symbols
# run.sh case <name> [order]  runs one case in a fresh process and prints its log
set -eu
cd "$(dirname "$0")"
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
# Only for the Android target: BoltFFI also builds the crate for this computer to read its exports.
export CXXSTDLIB_aarch64_linux_android=c++_static
# BoltFFI sets the C compiler but not the C++ one, which Luau needs.
export CXX_aarch64_linux_android="$ANDROID_HOME/ndk/28.2.13676358/toolchains/llvm/prebuilt/darwin-x86_64/bin/aarch64-linux-android28-clang++"
APP=dev.perigee.spike.counter
ADB="$ANDROID_HOME/platform-tools/adb -s emulator-5554"
case "$1" in
build)
  (cd bridge && mise exec -- boltffi -v pack android --release --deny-skipped)
  cd android
  # `clean`: the toolchain doesn't notice a changed file in jniLibs.
  mise exec -- kotlin clean >/dev/null
  mise exec -- kotlin build -v release
  mise exec -- kotlin build -v debug
  mkdir -p ../artifacts
  # A debuggable app runs with CheckJNI on.
  find build/tasks -name '*debug*.apk' -exec cp {} ../artifacts/app-debug.apk \;
  find build/tasks -name '*-unsigned.apk' -exec cp {} ../artifacts/app.apk \;
  JAVA_HOME="$(mise where java)" "$ANDROID_HOME/build-tools/37.0.0/apksigner" sign \
    --ks "$HOME/.android/debug.keystore" --ks-pass pass:android ../artifacts/app.apk
  find build/tasks -path '*outputs/mapping/release*' -name '*.txt' -exec cp {} ../artifacts/ \;
  cp ../bridge/dist/symbols/*.zip ../artifacts/
  ls -l ../artifacts ;;
case)
  # A fresh install: `install -r` brings the previous activity back, and its case runs as well.
  $ADB uninstall $APP >/dev/null 2>&1 || true
  $ADB install "artifacts/${APK:-app.apk}" >/dev/null
  $ADB logcat -c
  $ADB shell am start -W -n $APP/.MainActivity --es case "$2" --es order "${3:-engine}" >/dev/null
  i=0
  while [ $i -lt 90 ]; do
    $ADB logcat -d | grep -q "PERIGEE_SPIKE.*END \|F DEBUG.*backtrace\|FATAL EXCEPTION" && break
    i=$((i+1)); sleep 1
  done
  sleep 1
  $ADB logcat -d | grep -E "PERIGEE_SPIKE|F DEBUG|FATAL|AndroidRuntime: |UnsatisfiedLink|CheckJNI|JNI DETECTED" || true ;;
esac
