# Cross-build notes: Linux and macOS binaries from Windows

The project ships prebuilt binaries for Windows, Linux (x64), macOS (Apple Silicon) and macOS (Intel).
The Windows binary is built and tested natively; the Linux and macOS binaries are cross-compiled from a
Windows development machine with no Linux/macOS runner available. They are provided as a convenience and
should be tested on your distribution/OS version. This document records how they were produced and what
was verified statically.

## Shared preparation

```powershell
rustup target add x86_64-unknown-linux-gnu x86_64-unknown-linux-musl aarch64-apple-darwin x86_64-apple-darwin
```

Tooling used outside the repository (not required for a native build):

- Rust 1.99 stable (`x86_64-pc-windows-msvc` host toolchain)
- [Zig](https://ziglang.org/) 0.17.1 (Windows x64)
- [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) 0.25.1

## Linux x64 (glibc 2.17 baseline)

```powershell
cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.17 --locked
```

- Output: `target\x86_64-unknown-linux-gnu\release\farbkonvertierer`
- ELF64 x86-64, interpreter `/lib64/ld-linux-x86-64.so.2`
- `DT_NEEDED`: `libm.so.6`, `libc.so.6`, `ld-linux-x86-64.so.2`, `libpthread.so.0`, `libdl.so.2`
- Symbol versions reference `GLIBC_2.17` only (no newer glibc symbols)
- GUI system libraries (`libX11`, `libxkbcommon`, `libwayland-client`, EGL/OpenGL, D-Bus for the native
  file dialog) are loaded at runtime through `dlopen`/`x11rb`/`wayland-client`/`ashpd`; the binary itself
  links only against glibc.

A fully static musl variant can also be linked with `rust-lld` from the Windows host (the musl target
ships self-contained CRT objects and `libc.a`; an empty `libdl.a` stub satisfies the `-ldl` link flag because
musl includes `dlopen` in libc). The static musl binary is not shipped because `dlopen` of glibc-built
desktop libraries from a musl process is less reliable than a regular glibc binary.

## macOS (arm64 and x64)

Cross-linking Mach-O requires an Apple SDK for framework stubs. No Xcode SDK was available, so the binaries
were linked with Zig and minimal hand-written TAPI `.tbd` stubs for the frameworks referenced by the
dependencies:

- Frameworks: `AppKit`, `ApplicationServices`, `Carbon`, `CoreFoundation`, `CoreGraphics`, `CoreVideo`,
  `Foundation`, `OpenGL`
- Libraries: `libobjc`, `libiconv` (plus Zig's bundled `libSystem.tbd`)

The linker wrapper calls Zig's C compiler driver for the target and passes minimal framework stubs and
`-undefined dynamic_lookup`:

```text
zig cc -target aarch64-macos.11.0 -F <stubs>\frameworks -L <stubs>\libs -Wl,-undefined,dynamic_lookup %*
zig cc -target x86_64-macos.10.13    -F <stubs>\frameworks -L <stubs>\libs -Wl,-undefined,dynamic_lookup %*
```

built with:

```powershell
$env:CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER = "...\zigcc-aarch64-mac.bat"
cargo build --release --target aarch64-apple-darwin --locked

$env:CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER = "...\zigcc-x86_64-mac.bat"
cargo build --release --target x86_64-apple-darwin --locked
```

What this produces:

- Mach-O 64-bit executables with `LC_LOAD_DYLIB` entries for the eight system frameworks, `libSystem`,
  `libiconv` and `libobjc`.
- Framework symbols are encoded as flat dynamic lookup (bind opcode special ordinal `-2`), so dyld resolves
  them from the loaded system frameworks at launch. libSystem symbols are bound normally.
- `LC_BUILD_VERSION` minOS 11.0.0 (arm64) and `LC_VERSION_MIN_MACOSX` 10.13.0 (x86_64).
- arm64 output is ad-hoc linker-signed by Zig's Mach-O backend (`LC_CODE_SIGNATURE` with SHA-256
  CodeDirectory, flags `CS_ADHOC | CS_LINKER_SIGNED`), which is required on Apple Silicon. x86_64 output is
  unsigned; macOS Gatekeeper may still require clearing the quarantine attribute on downloaded copies.

**Caveats:** these macOS binaries are experimental because they were linked without Apple's SDK and cannot
be executed on the build machine. The straightforward, fully supported path is to build natively on a Mac
with Xcode command-line tools (or on a macOS GitHub Actions runner):

```bash
cargo build --release
codesign --force --sign - target/release/farbkonvertierer   # optional ad-hoc signing
```

## What was verified

Static checks on the shipped artifacts:

- Linux: ELF64 header, interpreter, `DT_NEEDED` list, glibc version symbols (≤ 2.17), embedded version
  string `0.6.0`.
- macOS arm64/x64: Mach-O CPU types (`0x0100000C` / `0x01000007`), load commands, 11 dylib entries,
  deployment targets, flat-lookup bind opcodes for framework symbols, ad-hoc code signature (arm64), and
  embedded version string `0.6.0`.
- Windows: native release build, executed `--version` and conversion checks, Pillow/ImageCms TIFF validation,
  the 597 MP Corel TIFF regression test (load, analysis, 8-bit CMYK TIFF and 16-bit BigTIFF export), GUI
  feature checks (pinned measurements, eyedropper/spot calibration incl. direct C/M/Y/K shifts, templates,
  built-in PSO Coated v3 Max Fidelity template), CLI preset resolution for built-in template names plus
  the OKLCh + CMYK spot calibration template, and PDF/X export (all five standards with pypdf, embedded
  ICC output intent, TrimBox/BleedBox, edge bleed).

The Linux and macOS binaries have **not** been run on real Linux/macOS hardware yet. Feedback and issues
from native runs are welcome.

## Archive contents

| Archive | Binary | Docs |
|---|---|---|
| `farbkonvertierer-windows-x64.zip` | `farbkonvertierer.exe` | `README.md`, `README.de.md`, `LICENSE` |
| `farbkonvertierer-linux-x64.tar.gz` | `farbkonvertierer` (0755) | `README.md`, `README.de.md`, `LICENSE` |
| `farbkonvertierer-macos-arm64.tar.gz` | `farbkonvertierer` (0755) | `README.md`, `README.de.md`, `LICENSE` |
| `farbkonvertierer-macos-x64.tar.gz` | `farbkonvertierer` (0755) | `README.md`, `README.de.md`, `LICENSE` |
