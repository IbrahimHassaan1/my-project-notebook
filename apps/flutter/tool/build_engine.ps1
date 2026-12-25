# Builds the native `ink-flutter` engine and drops it where the Flutter shell
# expects to find it.
#
#   .\build_engine.ps1            # Windows: target/release/ink_flutter.dll
#   .\build_engine.ps1 -Android   # Android: jniLibs .so files (needs the NDK)
#
# Run it from anywhere; paths are resolved relative to this script.
param(
    [switch]$Android,
    # Absolute path to an Android NDK. Defaults to the newest one under
    # %LOCALAPPDATA%\Android\Sdk\ndk.
    [string]$Ndk,
    [int]$ApiLevel = 24
)

$ErrorActionPreference = "Stop"

$FlutterDir = Split-Path -Parent $PSScriptRoot           # apps/flutter
$RepoRoot = Split-Path -Parent (Split-Path -Parent $FlutterDir) # repository root
$Manifest = Join-Path $RepoRoot "Cargo.toml"
# Honor CARGO_TARGET_DIR if the environment sets one; otherwise the default.
$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $RepoRoot "target" }

function Build-Windows {
    Write-Host "cargo build --release -p ink-flutter (host)" -ForegroundColor Cyan
    cargo build --release -p ink-flutter --manifest-path $Manifest
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

    $dll = Join-Path $TargetDir "release/ink_flutter.dll"
    if (-not (Test-Path $dll)) { throw "expected $dll to exist after build" }

    # `flutter run -d windows` starts with cwd = apps/flutter, and the loader
    # probes ./ink_flutter.dll first, so dropping it here is enough for dev.
    $dest = Join-Path $FlutterDir "ink_flutter.dll"
    Copy-Item $dll $dest -Force
    Write-Host "Copied engine to $dest" -ForegroundColor Green
    Write-Host "Tip: set INK_FLUTTER_LIB to override the lookup at runtime." -ForegroundColor DarkGray
}

function Resolve-Ndk {
    if ($Ndk) { return $Ndk }
    $ndkRoot = Join-Path $env:LOCALAPPDATA "Android\Sdk\ndk"
    if (-not (Test-Path $ndkRoot)) {
        throw "No NDK found at $ndkRoot. Pass -Ndk <path> or install one via Android Studio."
    }
    $latest = Get-ChildItem $ndkRoot -Directory | Sort-Object Name -Descending | Select-Object -First 1
    return $latest.FullName
}

function Build-Android {
    $ndkPath = Resolve-Ndk
    $toolchain = Join-Path $ndkPath "toolchains/llvm/prebuilt/windows-x86_64/bin"
    if (-not (Test-Path $toolchain)) {
        throw "NDK toolchain not found under $ndkPath (windows-x86_64)."
    }

    $targets = @{
        "aarch64-linux-android"    = "arm64-v8a"
        "armv7-linux-androideabi"  = "armeabi-v7a"
    }

    # Pass each target as a separate argument (PowerShell expands an array
    # to native commands element-by-element; a joined string is one bad arg).
    rustup target add @($targets.Keys)

    foreach ($target in $targets.Keys) {
        $triple = if ($target -eq "armv7-linux-androideabi") { "armv7a-linux-androideabi" } else { "aarch64-linux-android" }
        $linker = Join-Path $toolchain "$triple$ApiLevel-clang.cmd"
        $env:CC = $linker
        # Cargo wants CARGO_TARGET_<UPPER_SNAKE>_LINKER; build the name
        # dynamically (a $env: literal can't interpolate a key).
        $envKey = "CARGO_TARGET_" + ($target -replace '-', '_').ToUpper() + "_LINKER"
        Set-Item -Path "Env:$envKey" -Value $linker

        Write-Host "cargo build --release -p ink-flutter --target $target" -ForegroundColor Cyan
        cargo build --release -p ink-flutter --manifest-path $Manifest --target $target
        if ($LASTEXITCODE -ne 0) { throw "cargo build for $target failed" }

        $so = Join-Path $TargetDir "$target/release/libink_flutter.so"
        $abi = $targets[$target]
        $destDir = Join-Path $FlutterDir "android/app/src/main/jniLibs/$abi"
        New-Item -ItemType Directory -Force -Path $destDir | Out-Null
        Copy-Item $so (Join-Path $destDir "libink_flutter.so") -Force
        Write-Host "Copied $abi lib to $destDir" -ForegroundColor Green
    }
    Write-Host "Gradle packages src/main/jniLibs automatically; no CMake needed." -ForegroundColor DarkGray
}

Build-Windows
if ($Android) { Build-Android }
