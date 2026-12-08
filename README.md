# KosmOS – Lightweight Rust x86-64 Desktop Operating System

**Developed by Yenoyosh**

**Current version: 9.2.5**

KosmOS is an experimental, lightweight, bare-metal x86-64 desktop operating system written primarily in Rust and NASM Assembly.

It is designed for low-resource hardware, independent operating system development, experimentation and research.

Unlike a Linux distribution, KosmOS implements its own kernel, filesystem, graphical desktop, hardware drivers, networking infrastructure, applications and boot mechanisms.

KosmOS is also intended to provide a foundation for other developers who want to create their own operating systems.

> How little computing power does a usable desktop operating system actually need?

---

## Project Status

KosmOS is under active development.

- Current generation: KosmOS V9
- Current release: 9.2.5
- Architecture: x86-64
- Kernel environment: bare metal, Rust `no_std`
- Primary hardware target: Fujitsu FUTRO S900
- Development started: April 2026
- Original project name: RustOS
- Author: Yenoyosh
- License: Yeno Software License 1.0 (YSL-1.0)

KosmOS is not based on Linux, Windows, BSD or another existing general-purpose operating system kernel.

External libraries are used for selected functionality, including cryptography, TLS, boot infrastructure and image decoding.

**KosmOS is experimental software and is not intended to replace a production operating system at its current development stage.**

---

## Research

KosmOS is part of a research project investigating the minimum hardware resources required for a usable x86-64 desktop operating system.

The project focuses on:

- Low memory consumption
- Low CPU requirements
- Small installation and boot payloads
- Efficient graphical rendering
- Reduced storage access
- Efficient hardware communication
- Native applications
- Modern network connectivity on old hardware
- Avoiding unnecessary software layers
- Continuous source code optimization
- Lossless image compression
- Responsive desktop operation
- Real hardware compatibility

Instead of continuously increasing system requirements, KosmOS attempts to increase functionality while reducing unnecessary resource consumption.

The project is being developed in connection with the German Jugend forscht research competition.

---

## Target Hardware

KosmOS is primarily developed and tested using a Fujitsu FUTRO S900 thin client.

| Component | Primary target hardware |
|---|---|
| Computer | Fujitsu FUTRO S900 |
| CPU | AMD G-T44R |
| Architecture | x86-64 |
| CPU cores | 1 |
| CPU clock | 1.2 GHz |
| RAM | 2 GB |
| Storage | 2 GB SSD |
| GPU | AMD Radeon HD 6250 |
| Firmware | Legacy BIOS |
| Network | Wired Ethernet |

This hardware was intentionally selected because of its limited computing resources.

KosmOS is not designed exclusively for the FUTRO S900. However, compatibility with other computers depends on their firmware, storage controllers, graphics hardware, USB controllers and network adapters.

These specifications describe the main research platform, not the absolute minimum system requirements.

QEMU is also supported as a development and testing environment.

### Hardware Compatibility

The project contains implementations or experimental support for:

- x86-64 processors
- Legacy BIOS
- UEFI
- SATA and AHCI storage
- Selected PCI and PCIe devices
- Selected Realtek Ethernet controllers
- PS/2 keyboards and mice
- USB keyboards and mice
- Framebuffer-based graphics
- AMD FUTRO-specific hardware handling
- High Definition Audio
- CPU frequency monitoring
- ACPI
- Thermal monitoring
- Battery information
- Interrupt controllers
- System timers
- Experimental multiprocessor infrastructure

The existence of a driver does not guarantee compatibility with every device implementing the corresponding standard.

Full hardware-accelerated graphics, universal USB support and broad modern hardware compatibility are not currently guaranteed.

---

## Feature Overview

### Kernel and System Architecture

- Custom x86-64 bare-metal kernel
- Rust `no_std` environment
- NASM Assembly boot components
- Custom memory management
- Dynamic heap allocation
- CPU and RAM monitoring
- Paging infrastructure
- Global Descriptor Table management
- Interrupt Descriptor Table management
- Hardware interrupt handling
- Programmable Interrupt Controller support
- CPU halt and low-level execution handling
- Spinlocks and synchronization mechanisms
- Hardware exception handling
- Kernel panic handling
- Desktop panic screen
- PCI device detection
- ACPI and experimental AML handling
- Hardware-specific initialization
- System protection infrastructure
- Boot diagnostics
- Performance measurement infrastructure
- Random number generation
- Experimental SMP support

### Boot and Installation

- Legacy BIOS boot
- Experimental UEFI boot
- USB-HDD installation images
- Custom multistage bootloader
- FileBoot technology
- Separate kernel and preloader files
- Installation and setup interface
- Installation drive selection
- Version identification
- Boot payload verification
- Optional startup animation
- Graphical login interface
- User setup
- Recovery-related functionality
- Explicit filesystem erase confirmation
- Component-based system updates
- BIOS and UEFI build scripts

### Graphical Desktop

KosmOS features a custom graphical desktop environment rather than a terminal-only interface.

Desktop features include:

- Graphical windows
- Window movement
- Window resizing
- Window controls
- Taskbar
- Start menu
- Desktop icons
- Application launcher
- More Apps interface
- Light and dark themes
- Custom fonts
- Custom icons and symbols
- Graphical mouse cursors
- Keyboard and mouse interaction
- Graphical settings
- Network controls
- Sound controls
- Wallpaper selection
- Wallpaper previews
- Optional startup animations
- Graphical terminal
- Fullscreen browser media interface
- Recycle-related desktop functionality
- Optimized screen redraw infrastructure
- Software-based framebuffer rendering

The desktop is implemented directly within the KosmOS kernel environment.

It does not depend on X11, Wayland, a Linux desktop environment or an external graphical toolkit.

### KosmFS V9

KosmFS is the custom filesystem used by KosmOS.

Features include:

- Persistent file storage
- Directory structures
- File creation
- Directory creation
- File reading and writing
- File copying
- File moving
- File renaming
- File deletion
- Directory deletion
- Filesystem space information
- Block-oriented file access
- Dynamic allocation according to actual file size
- Support for installed applications and system resources
- Persistent system settings
- User files
- Separate system and user directories
- Internal filesystem metadata management
- Explicit formatting confirmation
- FileBoot integration

| Specification | KosmFS V9 |
|---|---:|
| Maximum regular user file size | 5 MiB |
| Maximum filesystem entries | 640 |
| Target user file capacity | At least 500 files, subject to available entries and storage |
| Configured filesystem storage area | 800 MiB |
| Internal path length constant | 128 bytes |

The filesystem entry limit includes files and directories.

Special system files, such as the kernel, have a larger file size allowance.

KosmFS does not currently provide the compatibility, crash recovery guarantees or extensive testing of established production filesystems.

Always maintain external backups of important files.

### File Explorer

- Graphical file navigation
- Directory browsing
- File selection
- File management
- Opening files in associated applications
- Text document handling
- Image file handling
- ZIP file handling
- System and user directory access

### EDT – Text Editor

EDT is the native KosmOS text editor.

Features include:

- Graphical editor
- ShellOnly editor
- Text file creation
- Opening existing files
- Editing and saving documents
- Scrolling
- Keyboard input
- Support for regular text files up to 5 MiB
- Paged file reading
- Bounded text read cache
- Separate handling of modifications
- Block-oriented saving

The current paged EDT uses a 16 KiB read window rather than requiring a permanent 5 MiB read buffer.

Additional memory is required for editor state, modifications and other operations.

Version 9.2.5 includes a cache invalidation fix intended to make newly typed text immediately visible.

### MiniShell

KosmOS includes its own command-line shell.

Available functionality includes:

- Interactive command execution
- Filesystem navigation
- File management
- Text editing
- System information
- CPU and RAM diagnostics
- Network diagnostics
- HTTP and HTTPS testing
- Storage diagnostics
- Hardware diagnostics
- Sound controls
- Language settings
- Font and color settings
- Script execution
- XC execution
- Hash generation
- Mathematical operations
- Variables
- Conditional operations
- Loops
- Desktop and ShellOnly mode switching
- Recovery-related commands
- System update operations

Example commands:

```text
help
version
about
fs ls
fs pwd
fs cd
fs mkdir
fs cat
fs write
fs copy
fs move
fs rename
fs delf
fs delfol
fs free
edt
explorer
network
ntw
ntw rescan
dhcp
dns
ping
http
https test
webstatus
thermal
battery
sound
volume
perfdiag
shellonly
desktopmode
```

Use `help` inside KosmOS to discover available commands and their syntax.

### Networking

KosmOS implements its own bare-metal networking infrastructure.

Features include:

- Ethernet communication
- Selected Realtek network adapter support
- Network hardware detection
- Network link monitoring
- DHCP
- DNS resolution
- Network diagnostics
- Ping functionality
- HTTP requests
- HTTPS requests
- TCP-related network infrastructure
- TLS 1.3 support
- Certificate verification infrastructure
- Certificate hostname and validity checks
- Built-in certificate trust resources
- HTTP response processing
- Chunked HTTP response handling
- Network-based downloads
- Network-based system updates
- Remote wallpaper catalog access

KosmOS does not require a separate host operating system to perform its native network operations.

Wireless networking, broad adapter compatibility and enterprise networking functionality are not guaranteed.

### Native Web Browser

KosmOS contains its own experimental browser infrastructure.

Browser-related functionality includes:

- HTTP and HTTPS navigation
- HTML parsing
- HTML entity decoding
- Document Object Model
- CSS processing
- Text rendering
- Image rendering
- Hyperlinks
- Basic form processing
- Browser downloads
- Experimental upload handling
- Cookies
- Experimental web storage
- Redirect handling
- Page navigation
- Experimental JavaScript processing through KosmJS
- Website-specific compatibility infrastructure
- JPEG decoding
- PNG decoding infrastructure
- YouTube thumbnail handling
- YouTube storyboard handling
- Graphical media player interface
- Fullscreen media interface

The browser is not Chromium, Gecko or WebKit.

KosmOS implements its own browser components, while selected external libraries assist with cryptography and image decoding.

### Browser Limitations

Modern websites are extremely complex.

The following features are still under development:

- Full JavaScript compatibility
- Modern CSS compatibility
- Modern browser APIs
- Complex authentication flows
- Google compatibility
- ChatGPT Web compatibility
- Reliable YouTube storyboard playback
- Actual YouTube video decoding
- Modern audio and video codecs

YouTube thumbnails or storyboard previews are not equivalent to actual video playback.

Do not assume that a website is fully supported simply because its initial page can be displayed.

### Foundation Complete

The Foundation Complete milestone will be reached when at least one of the following services becomes genuinely usable in KosmOS:

- Google
- ChatGPT Web
- YouTube

Only one of these three services is required.

Displaying a homepage, a thumbnail or an error message does not qualify as successful functionality.

As of version 9.2.5, Foundation Complete has not yet been confirmed.

---

## Native Applications

KosmOS contains several built-in applications and application interfaces.

| Application | Purpose |
|---|---|
| File Explorer | Navigate and manage files |
| EDT | Create and edit text documents |
| Terminal / MiniShell | Execute native system commands |
| Settings | Configure system and desktop preferences |
| System Information | Display hardware and operating system information |
| Web Browser | Experimental web access |
| Image Viewer | View supported image files |
| ZIP Extractor | Extract supported ZIP archives |
| Wallpaper Store | Download and manage additional wallpapers |
| Connect Four | Native Connect Four game with Yrengo AI |
| Tic-Tac-Toe | Native game with computer opponent |
| Tetris | Native game functionality |
| Snake | Example XC game |
| Yoshu | Experimental local assistant infrastructure |

Some applications have format restrictions, memory limits or incomplete functionality.

### Yrengo

Yrengo is the native Connect Four computer opponent.

Its implementation includes:

- Multiple difficulty levels
- Bitboard-based game representation
- Bounded game-tree search
- Move evaluation
- Tactical move detection
- Fork recognition
- Search caching

Yrengo does not currently implement a complete perfect solution of Connect Four.

### Yoshu

KosmOS contains experimental assistant and model infrastructure under the Yoshu name.

This is not equivalent to running a modern general-purpose large language model locally.

### XC

XC is an experimental KosmOS-native application and scripting technology.

Features and infrastructure include:

- Custom XC file format
- Text and graphical execution modes
- Command interpretation
- Function handling
- Event-related infrastructure
- Permission levels
- RNG permission identifiers
- Example applications and games

XC is not currently a production-grade application sandbox.

---

## Original KosmOS Technologies

KosmOS contains several project-specific technologies developed to support resource-efficient operating system operation.

| Technology | Description |
|---|---|
| KosmFS | Custom filesystem |
| FileBoot | File-oriented kernel and preloader boot infrastructure |
| FileUpdate | Component-based operating system updates |
| WebUpdate | Network-based update distribution |
| ColorFusion | Compression and memory optimization for repeated graphical colors |
| PictureCompress | Shared compression of related graphical assets |
| CompactCore | Kernel and static memory footprint optimization work |
| KWP | KosmOS Wallpaper Package format |
| PCP | PictureCompress Package format |
| Fluent GUI | Current custom graphical interface infrastructure |
| FluentWave | Desktop interface and visual development |
| ColorWave | Desktop visual and wallpaper design |
| Smart Redraws | Reduction of unnecessary graphical updates |
| MiniShell | Native command-line interface |
| EDT | Native text editor |
| KosmJS | Experimental JavaScript infrastructure |
| XC | Experimental native application and script format |
| HSH | Hash-related functionality |
| KosmRandom | Random number generation infrastructure |
| BrowserCore | Native browser functionality |
| Yoshu Brain | Experimental assistant infrastructure |
| Yrengo | Native Connect Four AI |
| Setup | Native installation and user setup infrastructure |

Some names describe subsystems, design approaches or historical development concepts rather than completely independent software libraries.

### ColorFusion

ColorFusion is intended to reduce graphical memory consumption by compressing consecutive identical pixel colors and avoiding unnecessarily large graphical snapshots.

It is used in selected graphical operations, including window movement.

ColorFusion does not currently compress every framebuffer or every graphical surface.

Initial real hardware testing has indicated memory savings, although comprehensive comparative measurements are still required.

### PictureCompress

PictureCompress reduces the storage size of related graphical assets by using shared compression where beneficial.

It supports alternative encoding modes when shared compression does not provide an advantage.

PictureCompress packages use the `.pcp` extension.

The current implementation is used for selected KosmOS logos and startup graphics.

### CompactCore

CompactCore describes optimization work aimed at reducing the kernel footprint, unnecessary static memory allocation and redundant resources.

The objective is to avoid reserving memory that is not actually required by the operating system.

---

## Wallpaper Add-on Store

KosmOS contains its own experimental wallpaper distribution system.

Features include:

- HTTPS wallpaper catalog
- Wallpaper descriptions
- Small preview thumbnails
- Downloadable wallpaper packages
- Download progress indication
- Wallpaper installation
- Wallpaper uninstallation
- Offline installed-wallpaper list
- Selection of downloaded wallpapers in Settings
- Catalog refresh
- Package integrity verification
- Optional humorous store messages

There are no real purchases in the included wallpaper store.

### Wallpaper Collection

The project includes or provides packages for:

- Mystic Mountain
- Juvenile Western gull
- Saturn's north polar hexagon
- Light and dark desktop wallpapers
- Horsehead Nebula
- Rho Ophiuchi

Mystic Mountain is used as the default desktop wallpaper in the current generation.

### KWP File Format

KosmOS Wallpaper Packages use the `.kwp` file extension.

The KWP1 format contains:

- KWP1 magic identifier
- Image dimensions
- RGB565 pixel data
- Prediction mode
- Compressed image payload
- Decoded data size
- SHA-256 integrity information
- Zlib-compressed payload

Compression is lossless relative to the converted RGB565 pixel representation. Conversion from an original higher-color-depth image to RGB565 may reduce its color precision.

---

## Building KosmOS

### Development Environment

The provided build scripts primarily target Windows.

Required tools:

- Rust
- Rustup
- Cargo
- NASM
- Python 3
- PowerShell
- QEMU for virtual machine testing

Optional tools:

- Rufus for writing USB images
- Git
- Visual Studio Code
- Pillow for generating wallpaper packages

The project pins the following Rust toolchain:

```text
nightly-2026-02-01
```

Required Rust targets and components:

```text
x86_64-unknown-none
x86_64-unknown-uefi
llvm-tools-preview
```

Install the required toolchain with:

```powershell
rustup toolchain install nightly-2026-02-01
rustup component add llvm-tools-preview --toolchain nightly-2026-02-01
rustup target add x86_64-unknown-none --toolchain nightly-2026-02-01
rustup target add x86_64-unknown-uefi --toolchain nightly-2026-02-01
```

Make sure NASM, Python and Cargo are accessible from the command line.

### BIOS USB Image

Run from the root of the project:

```cmd
build_usb_bios_stick_image.bat
```

Alternatively, the underlying Cargo build command is:

```cmd
cargo clean -p xtask
cargo xtask build-usb-bios-image --release
```

The Windows batch script additionally performs image verification and prepares the WebUpdate files.

The generated BIOS USB installation image is located at:

```text
target/release/kosmosv9-usb-bios.img
```

The raw installer image has a fixed container size of 64 MiB.

This is not equivalent to the actual operating system boot payload size or installed storage consumption.

### UEFI Image

Run:

```cmd
build_usb_uefi_image.bat
```

Generated outputs include:

```text
target/release/kosmosv9-usb-uefi.img
target/release/UEFI_USB_FILES/
```

UEFI is an experimental alternative boot path.

The BIOS installation route is recommended for the primary FUTRO S900 research platform.

UEFI compatibility should be independently tested on the intended hardware before installation.

### Complete Build

Run:

```cmd
build.bat
```

This builds the BIOS and UEFI outputs and prepares the WebUpdate package.

### Kernel-Only Build

Run:

```cmd
build_kernel_only_v925.bat
```

This is intended for development and kernel-specific build operations.

### Build Cache

The Cargo `target/` directory can significantly accelerate subsequent builds.

The main build scripts perform:

```cmd
cargo clean -p xtask
```

This prevents stale xtask executables from accidentally generating images for the wrong KosmOS release.

The remaining Cargo build cache can be retained.

Do not manually bypass release identity verification.

---

## Testing in QEMU

After building the BIOS image, run:

```cmd
start_usb_bios_image_vm.bat
```

Or use QEMU directly:

```cmd
qemu-system-x86_64 -drive file=target/release/kosmosv9-usb-bios.img,format=raw,if=ide -m 512M
```

The 512 MiB configuration is the provided virtual machine launch configuration, not a verified absolute minimum RAM requirement.

Use a separate disposable virtual disk when testing installation to an internal storage device.

Never attach an important physical drive to an experimental installation test.

Virtual machine compatibility does not guarantee physical hardware compatibility.

---

## Installation on Real Hardware

> **WARNING: KosmOS installation can overwrite partitions, boot sectors, filesystem metadata and existing data.**

Only install KosmOS on a dedicated test computer or an expendable storage device.

Do not install KosmOS on a computer containing important data without a complete external backup.

### Recommended BIOS Installation Procedure

1. Download or clone the KosmOS source code.
2. Install the required development tools.
3. Build the BIOS USB image.
4. Ensure that image verification has completed successfully.
5. Connect an expendable USB stick.
6. Open Rufus or another raw disk image writer.
7. Carefully select the correct USB device.
8. Select `kosmosv9-usb-bios.img`.
9. Write the image using raw/DD mode.
10. Connect the USB stick to the test computer.
11. Open the computer's firmware boot menu.
12. Boot from the USB device in Legacy BIOS mode.
13. Follow the KosmOS installation interface.
14. Carefully verify the selected destination drive.
15. Confirm installation only when the correct drive has been selected.
16. Complete the filesystem and user setup.
17. Restart the computer and remove the installation USB when appropriate.

### KosmFS V9 Installation

Older filesystem layouts may be incompatible with KosmFS V9.

A clean USB installation is recommended when upgrading from a release using an incompatible filesystem layout.

The following confirmation may be requested:

```text
ERASE KOSMFS
```

**This operation permanently deletes existing KosmFS files.**

Do not enter this confirmation unless all important files have already been backed up externally.

Pressing Enter instead of entering the erase confirmation is intended to preserve existing files, but an incompatible filesystem may remain unusable until properly recreated.

### Installation Safety Notes

- Always verify the target drive.
- Do not install onto your primary Windows or Linux disk.
- Do not interrupt installation.
- Do not disconnect the installation media during active writes.
- Do not interrupt a filesystem format.
- Keep a working recovery USB available.
- Secure Boot compatibility is not guaranteed.
- Dual-boot compatibility is not guaranteed.
- Modern NVMe-only computers may not be compatible.
- Keep important files outside KosmOS.
- Experimental filesystem code may contain undiscovered bugs.
- An installation image passing verification does not guarantee successful operation on every computer.

---

## FileBoot Architecture

KosmOS uses a file-oriented boot infrastructure.

Important system files include:

```text
/SYSTEM/64/ich.bin
/SYSTEM/64/ich.bin.header
/SYSTEM/64/hoch.elf
/SYSTEM/64/hoch.elf.header
/SYSTEM/64/yo.shi
```

| File | Purpose |
|---|---|
| ich.bin | FileBoot preloader component |
| hoch.elf | Operating system kernel |
| ich.bin.header | Preloader metadata |
| hoch.elf.header | Kernel metadata |
| yo.shi | Local update commit information |

Do not manually rename, remove or replace these system files.

FileBoot and FileUpdate require compatible boot layouts and metadata.

---

## WebUpdate and Self-Hosting

**Important for developers creating their own KosmOS forks: change the default server configuration before distributing your modified operating system.**

The current default update server is:

```text
https://minispiele.org/kosmos/updates/
```

The original infrastructure is operated separately from the source code repository.

The Yeno Software License does not automatically grant unlimited access to the original author's servers or online infrastructure.

### Preparing WebUpdate Files

Run:

```cmd
build_web_update_925.bat
```

Alternatively, after successfully building the BIOS image:

```cmd
python prepare_update.py target/release/kosmosv9-usb-bios.img UPLOAD --expect-version 9.2.5
```

The generated update files are located in:

```text
UPLOAD/
```

Required files:

```text
UPLOAD/
├── hoch.elf
├── hoch.elf.header
├── ich.bin
├── ich.bin.header
└── latest_version.txt
```

### Publishing Updates

Upload the kernel, preloader and corresponding headers first.

Upload `latest_version.txt` only after all other files are completely uploaded.

The current FileUpdate implementation does not require the older `latest.img` update package.

The old UTV1 fallback has been removed.

### Changing the Update Server

Edit:

```text
kernel/src/updater.rs
```

The default configuration includes:

```rust
const HOST: &str = "minispiele.org";

const FILE_KERNEL_HEADER: &str =
    "/kosmos/updates/hoch.elf.header";

const FILE_BOOT_HEADER: &str =
    "/kosmos/updates/ich.bin.header";

const FILE_KERNEL: &str =
    "/kosmos/updates/hoch.elf";

const FILE_BOOT: &str =
    "/kosmos/updates/ich.bin";
```

Replace the hostname and paths with the configuration of your own server.

Also search the updater and associated code for version-check endpoints and other references to the original server.

Use a hostname without the `https://` prefix in the `HOST` constant.

The server should provide compatible HTTPS connections and normal static file responses.

After changing the server configuration, rebuild the operating system.

### Update Compatibility

Before distributing an update, verify that the installed and new releases have compatible boot layouts and kernel slots.

The repository includes:

```text
tools/check_update_pair.py
```

Use this tool to compare generated update packages before publishing.

If the update layouts are incompatible, perform a new USB installation instead.

### Update Security Notes

- Do not publish partially generated update packages.
- Do not publish a version file before the component files.
- Do not mix files from different releases.
- Do not manually modify component headers.
- Do not disable certificate validation to work around server problems.
- Keep external copies of working releases.
- SHA-256 integrity checks are not equivalent to independent digital publisher signatures.
- Protect your update server against unauthorized modifications.
- Do not distribute a fork that automatically installs updates intended for the original KosmOS release.

---

## Hosting Your Own Wallpaper Store

Edit the following file:

```text
kernel/src/wallpaper_store.rs
```

Default configuration:

```rust
const HOST: &str = "minispiele.org";
const BASE: &str = "/kosmos/addon/store/wallpapers/";
```

Change these values to point to your own server.

The initial catalog is located in:

```text
addonstore/output/
```

Example catalog structure:

```text
wallpapers/
├── index.txt
├── dscrptn_0.txt
├── pctr_0.kwp
├── thumb_0.jpg
├── dscrptn_1.txt
├── pctr_1.kwp
└── thumb_1.jpg
```

Upload the catalog index last.

### Creating Additional Wallpaper Packages

Install Pillow:

```cmd
python -m pip install Pillow
```

Create a new wallpaper package:

```cmd
python addonstore/build_wallpaper.py image.png 3 --name "Example Wallpaper" --author "Author" --license "License" --source "https://example.org/original" --description "Description" --width 1280 --height 720
```

The wallpaper builder generates metadata, a compressed KWP package, a small JPEG thumbnail and an updated catalog index.

The catalog supports nonconsecutive numerical IDs.

Installed wallpaper data is stored in:

```text
/USER/WALLPAPERS/
```

### Web Server Configuration Notes

The wallpaper store does not require a PHP API.

Use normal static HTTPS responses.

Make sure your server:

- Allows access to the wallpaper catalog.
- Allows access to `.txt`, `.kwp` and `.jpg` files.
- Does not block native KosmOS requests solely because they lack a browser Referer header.
- Does not modify compressed KWP payloads.
- Returns appropriate Content-Length information.
- Uses certificates compatible with KosmOS's TLS implementation.

Do not disable unrelated security protections across your entire website.

Configure narrowly scoped exceptions for the required public resources.

Only distribute images for which you have the necessary redistribution rights.

---

## Languages

KosmOS contains:

- German
- English
- Experimental TS language mode inspired by Taushiro

Translation coverage is not yet complete.

The experimental TS vocabulary should not be understood as a linguistically verified or complete Taushiro translation.

Contributions improving translation quality are welcome.

---

## Project Structure

```text
KosmOS/
├── .cargo/
├── addonstore/
│   ├── output/
│   └── build_wallpaper.py
├── assets/
├── boot/
├── games/
├── kernel/
│   ├── assets/
│   ├── certs/
│   ├── src/
│   └── Cargo.toml
├── tools/
├── uefi_asm_boot/
├── uefi_custom_boot/
├── vendor/
├── xtask/
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml
├── credits.txt
├── prepare_update.py
├── build.bat
├── build_usb_bios_stick_image.bat
├── build_usb_uefi_image.bat
└── build_web_update_925.bat
```

### Important Source Modules

| File | Function |
|---|---|
| main.rs | Kernel entry and main execution |
| console.rs | Framebuffer and graphical rendering |
| storage.rs | KosmFS implementation |
| updater.rs | Component-based WebUpdate |
| edt.rs | Native editor |
| paged_edt.rs | Paged editor file access |
| fluent_shell.rs | Graphical desktop and application interfaces |
| desktop_windows.rs | Window infrastructure |
| desktop_events.rs | Desktop event processing |
| desktop_paint.rs | Desktop rendering |
| fluent_cursor.rs | Graphical cursors |
| fluent_layout.rs | Graphical layout |
| fluent_recycle.rs | Recycle functionality |
| colorfusion.rs | Graphical compression |
| picturecompress.rs | Image package decompression |
| wallpaper.rs | Wallpaper handling |
| wallpaper_store.rs | Wallpaper distribution |
| browser.rs | Browser infrastructure |
| browser_engine.rs | Browser engine |
| browser_forms.rs | Form handling |
| browser_images.rs | Browser image handling |
| browser_downloads.rs | Browser downloads |
| browser_upload.rs | Experimental uploads |
| browser_text.rs | Browser text processing |
| html_parser.rs | HTML parsing |
| dom.rs | Document Object Model |
| dom_runtime.rs | DOM runtime infrastructure |
| css.rs | CSS processing |
| kosmjs.rs | Experimental JavaScript engine |
| chatgpt_compat.rs | Experimental ChatGPT compatibility |
| media.rs | Browser media infrastructure |
| https.rs | HTTPS communication |
| tls_transport.rs | TLS network transport |
| tls_verify.rs | Certificate verification |
| tls_entropy.rs | TLS entropy handling |
| tls_clock.rs | TLS time infrastructure |
| networkhandle.rs | Network management |
| ntwdrv.rs | Ethernet driver |
| ahci.rs | AHCI storage handling |
| pci.rs | PCI device infrastructure |
| acpi.rs | ACPI infrastructure |
| aml.rs | Experimental AML processing |
| interrupts.rs | Interrupt handling |
| paging.rs | Memory paging |
| cpuhandle.rs | CPU monitoring |
| ramhandle.rs | RAM monitoring |
| thermal.rs | Thermal monitoring |
| batteryhandle.rs | Battery handling |
| futro_gpu.rs | FUTRO-specific graphics compatibility |
| usb_legacy.rs | USB controller infrastructure |
| usb_hid.rs | USB input devices |
| keyboard.rs | Keyboard handling |
| mouse.rs | Mouse handling |
| snddrv.rs | Sound infrastructure |
| hda_audio.rs | HD Audio infrastructure |
| xc.rs | XC runtime |
| script_engine.rs | Script processing |
| connect_four.rs | Connect Four and AI |
| tic_tac_toe.rs | Tic-Tac-Toe |
| yoshu_assistant.rs | Experimental assistant interface |
| yoshu_brain.rs | Experimental assistant infrastructure |
| ts_lang.rs | Experimental TS language mode |
| version.rs | Central release identity |

Most of these files are modules of the KosmOS kernel rather than independent Rust crates.

---

## Development History

KosmOS originally started under the name RustOS in April 2026.

| Generation | Development period |
|---|---|
| RustOS V0 | Initial operating system experiment |
| RustOS V1 | Early development |
| RustOS V2 | Early console and shell development |
| RustOS V3 | Continued operating system development |
| RustOS V4 | Later RustOS development |
| RustOS V4.9 | Late RustOS generation |
| KosmOS V5 | Transition to the KosmOS name |
| KosmOS V6 | Continued system development |
| KosmOS V7 | Extensive desktop and system development |
| KosmOS V8 | Browser, networking, boot and infrastructure development |
| KosmOS V9 | FileBoot, FileUpdate and resource optimization |

Historical development versions are archived separately where available.

Not every intermediate development release has been preserved.

---

## Version 9.2.5

Major development work includes:

- KosmFS V9 improvements inherited from the preceding releases
- Paged EDT infrastructure
- EDT cache invalidation correction
- Improved ShellOnly editor rendering
- Browser compatibility changes
- Improved HTTP response processing
- Improved ChatGPT JSON response handling
- YouTube storyboard dimension checks
- Media decoder limit improvements
- CPU clock display improvements
- Removal of redundant compiler warning sources
- Removal of obsolete migration calls
- Automatic xtask cleanup in the main build scripts
- Component-based FileUpdate
- Wallpaper store improvements
- Continued ColorFusion integration
- Continued PictureCompress integration

These changes do not imply that every affected subsystem has passed complete regression testing.

---

## Optimization Philosophy

KosmOS follows a continuous optimization philosophy.

Development should not consist only of adding new features.

Existing functionality should also be reviewed for:

- Redundant code
- Unnecessary memory allocation
- Unnecessary filesystem writes
- Repeated computations
- Unnecessary CPU activity
- Obsolete fallback systems
- Duplicate implementations
- Unused assets
- Unused imports
- Unnecessary dependencies
- Inefficient rendering
- Excessive temporary buffers
- Unnecessary file copies

A new abstraction is useful when it improves maintainability and eliminates redundant implementations.

Reducing the number of source code lines is not an objective by itself.

Correctness, stability, performance and maintainability are more important than simply making the source code shorter.

**More functionality should not automatically mean more resource consumption.**

---

## Known Limitations and Important Warnings

KosmOS is a research and hobby operating system.

It has not undergone the security auditing, compatibility testing or reliability validation expected from production operating systems.

Important limitations include:

- Incomplete modern browser compatibility
- Incomplete JavaScript support
- No confirmed full Google compatibility
- No confirmed full ChatGPT Web compatibility
- Missing complete YouTube video decoding
- Limited image decoder resources
- Limited hardware compatibility
- Experimental UEFI support
- Limited network adapter support
- Limited filesystem capacity
- Incomplete filesystem crash recovery
- Limited USB support
- Experimental application permission mechanisms
- Incomplete language translations
- Possible kernel panics
- Possible freezes
- Possible data loss
- Possible graphical rendering errors
- Incomplete power management
- Limited hardware acceleration
- No guarantee of compatibility between arbitrary releases

A displayed CPU frequency of 1.2 GHz does not necessarily mean that the CPU is operating at 100% utilization.

CPU frequency and CPU utilization are different measurements.

### Security

Do not use the KosmOS browser for sensitive financial transactions, confidential communications or important authentication operations.

Do not store important passwords or private credentials on experimental KosmOS installations.

Experimental API-related functionality is not equivalent to a secure, fully supported credential-management system.

Report security problems responsibly.

---

## Roadmap

Future development objectives include:

- Achieve Foundation Complete
- Improve Google compatibility
- Improve ChatGPT Web compatibility
- Implement actual video decoding
- Improve browser standards support
- Expand KosmJS
- Reduce idle CPU consumption
- Improve CPU power management
- Improve hardware compatibility
- Improve USB support
- Improve filesystem reliability
- Improve FileUpdate robustness
- Expand native applications
- Improve XC
- Improve Yoshu
- Optimize ColorFusion
- Optimize PictureCompress
- Reduce memory consumption
- Reduce unnecessary storage operations
- Reduce compiler warnings
- Improve desktop responsiveness
- Improve graphical design consistency
- Improve translations
- Perform additional physical hardware testing

Development goals are subject to change.

No release schedule, deadline or feature completion date is guaranteed.

---

## Creating Your Own Operating System

KosmOS is intended to be a useful starting point for independent operating system developers.

You are encouraged to:

- Study the kernel
- Experiment with hardware drivers
- Modify the graphical interface
- Optimize existing components
- Develop your own applications
- Replace existing subsystems
- Create your own filesystem
- Develop a new browser
- Reuse individual modules
- Create independent operating systems
- Share your modified projects
- Publish your own compiled images
- Publish your modifications if desired

You do not have to publish your independently developed source code unless an applicable third-party license requires it.

Please preserve applicable author attributions, copyright notices and license information.

Example attribution:

```text
Based on KosmOS by Yenoyosh.
KosmOS Base (Modified).
```

For individual modules:

```text
KosmOS Module Base (Modified)
Originally developed by Yenoyosh.
```

Developers may distribute independent projects under their own names and retain ownership of their original contributions.

Commercial use and sales require permission under the applicable license.

Configure your own update server and online infrastructure before distributing independent forks.

---

## Contributing

Contributions, suggestions and constructive feedback are welcome.

Potential contribution areas:

- Hardware drivers
- Rust and NASM development
- Browser development
- Memory management
- Filesystem development
- Networking
- Graphics
- Image compression
- Performance optimization
- GUI design
- Translations
- Documentation
- Testing
- Bug fixes

When reporting a problem, include:

- KosmOS version
- Hardware configuration
- BIOS or UEFI boot mode
- Installation method
- Relevant error messages
- Steps to reproduce the issue
- Screenshots where useful
- Compiler output where relevant

Please avoid submitting unnecessary generated files, large build caches or unrelated binary artifacts.

---

## Credits and Third-Party Licenses

KosmOS uses external software libraries and graphical resources.

These materials remain subject to their own copyright and licensing conditions.

### Fonts

**Noto Sans Regular**

Copyright © Google Inc. and Google LLC, as specified in the included notices.

License: SIL Open Font License 1.1.

Source: https://fonts.google.com/noto

### Wallpaper Resources

**Juvenile Western gull**

Lee Karney / USFWS.

Public Domain.

Source: https://www.fws.gov/media/juvenile-western-gull

**Mystic Mountain**

NASA, ESA, M. Livio and the Hubble 20th Anniversary Team (STScI).

CC BY 4.0.

Source: https://esahubble.org/images/heic1007a/

**Rho Ophiuchi**

NASA, ESA, CSA, STScI, K. Pontoppidan and A. Pagan (STScI).

CC BY 4.0.

Source: https://esawebb.org/images/weic2316a/

**Horsehead Nebula**

ESA/Euclid/Euclid Consortium/NASA, J.-C. Cuillandre and G. Anselmi.

CC BY-SA 3.0 IGO.

Source: https://www.esa.int/ESA_Multimedia/Images/2023/11/Euclid_s_view_of_the_Horsehead_Nebula

**Saturn's North Polar Hexagon**

Planetary Sciences Group, UPV/EHU and Cassini NASA/ESA.

Image dated February 26, 2013.

Referenced source: https://www.spektrum.de/news/ringplanet-saturn/1281541

The corresponding redistribution rights should be verified before redistributing this image.

Wallpaper images have been cropped, converted and compressed for use in KosmOS.

### External Rust Libraries

KosmOS uses numerous external Rust crates, including:

- bootloader
- bootloader_api
- x86_64
- pc-keyboard
- pic8259
- linked_list_allocator
- embedded-tls
- embedded-io
- rand_core
- rand_chacha
- sha2
- p256
- zune-jpeg

Additional direct and indirect dependencies are listed in the Cargo manifests and Cargo.lock.

All third-party software remains subject to its respective license.

See `credits.txt` and the applicable third-party license notices.

---

## License

Original KosmOS material is licensed under the **Yeno Software License 1.0 (YSL-1.0)**.

Copyright © 2026 Yenoyosh.

See [LICENSE.MD](LICENSE.MD) for the complete license conditions.

The license encourages independent development, optimization, education, research, module reuse and non-commercial redistribution with proper attribution.

Commercial use requires permission.

The Yeno Software License is a custom source-available license and is not an OSI-approved open-source license.

Third-party materials remain governed by their respective licenses.

---

## Disclaimer

KosmOS is experimental software.

It is provided without guarantees of stability, security, compatibility, availability or suitability for a particular purpose, to the extent permitted by applicable law.

Use KosmOS at your own risk.

Always keep backups.

---

## The KosmOS Philosophy

Use fewer resources.

Remove unnecessary complexity.

Build useful technology.

Learn how computers actually work.

Create something independent.

Share knowledge with other developers.

---

**KosmOS — Small hardware. Big ambitions.**


***Have fun testing, exploring, modifying and building upon KosmOS (: ***

Developed by **Yenoyosh**.

Since April 2026.
