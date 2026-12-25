#!/usr/bin/env bash
# Builds the native `ink-flutter` engine.
#
#   ./build_engine.sh            # host shared library (Windows/Linux/macOS)
#   ./build_engine.sh --android  # Android .so files into jniLibs (needs NDK)
#
set -euo pipefail

FlutterDir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RepoRoot="$(cd "$FlutterDir/../.." && pwd)"
Manifest="$RepoRoot/Cargo.toml"
# Honor CARGO_TARGET_DIR if the environment sets one; otherwise the default.
TargetDir="${CARGO_TARGET_DIR:-$RepoRoot/target}"

host_lib_name() {
    case "$(uname -s)" in
        Darwin) echo "libink_flutter.dylib" ;;
        MINGW* | MSYS* | CYGWIN*) echo "ink_flutter.dll" ;;
        *) echo "libink_flutter.so" ;;
    esac
}

build_host() {
    echo "cargo build --release -p ink-flutter (host)"
    cargo build --release -p ink-flutter --manifest-path "$Manifest"
    local lib
    lib="$(host_lib_name)"
    if [[ -f "$TargetDir/release/$lib" ]]; then
        cp "$TargetDir/release/$lib" "$FlutterDir/$lib"
        echo "Copied engine to $FlutterDir/$lib"
    fi
}

build_android() {
    local ndk="${ANDROID_NDK_HOME:-${ANDROID_NDK:-}}"
    if [[ -z "$ndk" ]]; then
        echo "Set ANDROID_NDK_HOME (or ANDROID_NDK) to your NDK path." >&2
        exit 1
    fi
    local host_tag
    case "$(uname -s)" in
        Darwin) host_tag="darwin-x86_64" ;;
        *) host_tag="linux-x86_64" ;;
    esac
    local toolchain="$ndk/toolchains/llvm/prebuilt/$host_tag/bin"
    local api="${DROID_API_LEVEL:-24}"

    declare -A abis=( [aarch64-linux-android]="arm64-v8a" [armv7-linux-androideabi]="armeabi-v7a" )
    rustup target add "${!abis[@]}"

    for target in "${!abis[@]}"; do
        local triple="aarch64-linux-android"
        [[ "$target" == "armv7-linux-androideabi" ]] && triple="armv7a-linux-androideabi"
        export CC="$toolchain/${triple}${api}-clang"
        export "CARGO_TARGET_${target^^}_LINKER"="$CC"
        echo "cargo build --release -p ink-flutter --target $target"
        cargo build --release -p ink-flutter --manifest-path "$Manifest" --target "$target"
        local dest="$FlutterDir/android/app/src/main/jniLibs/${abis[$target]}"
        mkdir -p "$dest"
        cp "$TargetDir/$target/release/libink_flutter.so" "$dest/libink_flutter.so"
        echo "Copied ${abis[$target]} lib to $dest"
    done
}

build_host
for arg in "$@"; do
    [[ "$arg" == "--android" ]] && build_android
done
