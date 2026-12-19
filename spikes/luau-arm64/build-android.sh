#!/bin/sh
# build-android.sh [interp|codegen]: builds the probe and the cdylib into target/android-<mode>.
set -eu
NDK="${ANDROID_NDK_HOME:-$HOME/Library/Android/sdk/ndk/28.2.13676358}/toolchains/llvm/prebuilt/darwin-x86_64/bin"
export CC_aarch64_linux_android="$NDK/aarch64-linux-android28-clang"
export CXX_aarch64_linux_android="$NDK/aarch64-linux-android28-clang++"
export AR_aarch64_linux_android="$NDK/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CXX_aarch64_linux_android"
# Codegen needs `__clear_cache` from the compiler runtime.
builtins="$("$CC_aarch64_linux_android" -print-libgcc-file-name)"
# One native library in the app, so link the C++ runtime statically.
export CXXSTDLIB=c++_static
# The static runtime needs its ABI half. Without `-z defs` a library missing it still links, then fails to load.
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-lc++abi -C link-arg=$builtins -C link-arg=-Wl,-z,defs"
features=""; [ "$1" = codegen ] && features="--features codegen"
mise exec -- cargo build --release --target aarch64-linux-android --target-dir "target/android-$1" $features
