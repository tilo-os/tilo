# Hardware profiles

Architecture and hardware model are separate build inputs. The default
`generic` image uses the platform firmware's boot description on either
x86-64 or ARM64. Registered profiles add model-specific firmware and an
optional device tree without changing the common build scripts.

A registered profile describes one machine, keyed on the identity its firmware
reports, never on which device tree a kernel happened to bind. A new generation
of a vendor's laptops gets its own profile. See
[Snapdragon X laptop generations](../../docs/snapdragon-x-laptop-generation.md)
for the firmware identifiers and upstream dependencies to check.

To prepare a test disk on another computer, follow the link for your
[Mac identifier](#apple-silicon-development), [laptop](#download-a-development-disk)
or board revision below. **Copy setup link** shares only the model and revision.
On the computer writing the disk, open that link and check the archive.
Save the startup and recovery instructions before taking the test device offline.

If Imager shows a QR code after reading your report, scan it with your
phone. For a recognized Mac, Snapdragon laptop or single-board computer,
the link can open the test guide for that model. Check the model, panel
and revision before using it. If the guide opens a list, choose the
matching model there. A Pi 5 report without an explicit D0 revision
cannot pick a disk for you. The QR code contains only a public guide
link. Your report and serial number stay on the computer. You can also
open [the guide](https://tilo.so/docs/install/?mode=os) and select
**Open Imager report**. Your browser reads the file locally.
On a single-board computer, check the model and revision printed on the
board. A reused microSD card can identify a different board. If the firmware
and boot files disagree, Imager opens the board list so you can check the
markings before choosing a disk.

## Write a downloaded test image

Use a spare card or external drive you can erase. Keep your original
boot media intact. Choose the exact model and board revision, then
check the downloaded `.img.zst` before writing it.

In the online guide, select the image to check it on this computer.
If the checksum differs, stop. The publisher may have updated the disk.
Download `SHA256SUMS` from the guide and select **Choose checksum file**
on the same page. The guide can check the new list without reading the
whole image again. If it still differs, discard the download.

With Imager built from this checkout, you can skip the separate unpacking
step in the examples below. From the repository root on Linux, run

```sh
t build --locked --profile lounge-local -p imager --bin imager
./target/lounge-local/imager
```

In Imager, select **Open with checksum…**. Choose the `.img.zst` download,
then the `SHA256SUMS` file from the same guide. You can also drop both
files together, in either order. Keep both original names. If you drop just
the archive, Imager waits for the checksum list. Cancelling the second
chooser leaves the new image unopened.

Imager checks the archive while unpacking it. When
the list includes the development disk’s `.img.sha256` entry, Imager also
checks the expanded bytes. You don’t need to download a third file.
A missing archive entry or a mismatch stops before drive selection.
A match checks file integrity only. It does not establish who made the disk.

If you already checked the download, choose **Browse** and open just
the image. Imager recognizes Zstandard even if the download lost
its `.zst` suffix. It unpacks a temporary copy on this computer before
you choose a drive. Allow up to 16 GiB for a board image or 64 GiB for a
Mac or laptop image. Cancelling here leaves the drive untouched.

Check the expanded size, drive model and capacity before confirming.
If you change the image, choose the destination again.
**Writing erases the entire destination.**

Local images can only be written as supplied. Opening one does not enable
guided installation or establish who published it. To check the expanded
SHA-256 independently, follow the manual unpacking steps below.

## Apple silicon development

M1–M4 Macs have no qualified Tilo installer. The standard ARM64 kernel uses
4 KiB pages. For Apple's [16 KiB I/O page size](https://asahilinux.org/docs/sw/broken-software/),
build and boot the separate development kernel on an ARM64 worker.

```sh
t test kernel-apple-16k-boot
printf "Run ID from t test? "
read -r run_id
t outputs --run "$run_id" kernel-apple-16k-build --to ../apple-build
```

For a quick check after editing a profile, `t test kernel-apple-trees` builds
the patched reference trees and checks the USB paths without compiling a
kernel. Use the full boot check above to verify the packaged result.

The full build starts with the same pinned kernel source and ARM64 configuration.
The [Apple fragment](../kernel/config-fragments/apple-16k.config) selects
16 KiB pages and adds `.apple16k` to the kernel release so modules stay
separate. The test boots the packaged kernel in QEMU, checks the page size
from userspace and exercises module signature enforcement. For each model below, the test checks the
packaged reference tree’s board and SoC identifiers and looks for an enabled
USB controller and PHY or the Studio PCIe path described below. It stages
the profile, resolves the drivers requested
for the initramfs and verifies that the UKI builder selects no static device
tree. Look for `TILO_KERNEL_PROFILE_OK` and the exact profile in the boot log.

On macOS, open **System Information → Hardware** and look for **Model
Identifier**, or run `sysctl -n hw.model`. Find that identifier in the table
and copy the board ID from the last column. You do not need the serial number.
On Linux, match both entries in the firmware device tree’s root `compatible`
property. For example, `apple,j473` and `apple,t8112` identify the base M2
Mac mini. See [Asahi’s device list](https://asahilinux.org/docs/hw/devices/device-list/)
for the identifier and SoC mapping.

| Mac | Chip | Model Identifier | SoC | Board ID |
| --- | --- | --- | --- | --- |
| MacBook Air 13″ | M1 | [MacBookAir10,1](https://tilo.so/docs/install/#disk=apple-j313) | t8103 | j313 |
| MacBook Air 13″ | M2 | [Mac14,2](https://tilo.so/docs/install/#disk=apple-j413) | t8112 | j413 |
| MacBook Air 15″ | M2 | [Mac14,15](https://tilo.so/docs/install/#disk=apple-j415) | t8112 | j415 |
| MacBook Pro 13″ | M1 | [MacBookPro17,1](https://tilo.so/docs/install/#disk=apple-j293) | t8103 | j293 |
| MacBook Pro 14″ | M1 Pro | [MacBookPro18,3](https://tilo.so/docs/install/#disk=apple-j314s) | t6000 | j314s |
| MacBook Pro 14″ | M1 Max | [MacBookPro18,4](https://tilo.so/docs/install/#disk=apple-j314c) | t6001 | j314c |
| MacBook Pro 16″ | M1 Pro | [MacBookPro18,1](https://tilo.so/docs/install/#disk=apple-j316s) | t6000 | j316s |
| MacBook Pro 16″ | M1 Max | [MacBookPro18,2](https://tilo.so/docs/install/#disk=apple-j316c) | t6001 | j316c |
| MacBook Pro 13″ | M2 | [Mac14,7](https://tilo.so/docs/install/#disk=apple-j493) | t8112 | j493 |
| MacBook Pro 14″ | M2 Pro | [Mac14,9](https://tilo.so/docs/install/#disk=apple-j414s) | t6020 | j414s |
| MacBook Pro 14″ | M2 Max | [Mac14,5](https://tilo.so/docs/install/#disk=apple-j414c) | t6021 | j414c |
| MacBook Pro 16″ | M2 Pro | [Mac14,10](https://tilo.so/docs/install/#disk=apple-j416s) | t6020 | j416s |
| MacBook Pro 16″ | M2 Max | [Mac14,6](https://tilo.so/docs/install/#disk=apple-j416c) | t6021 | j416c |
| iMac 24″ | M1 | [iMac21,1](https://tilo.so/docs/install/#disk=apple-j456) | t8103 | j456 |
| iMac 24″ | M1 | [iMac21,2](https://tilo.so/docs/install/#disk=apple-j457) | t8103 | j457 |
| Mac mini | M1 | [Macmini9,1](https://tilo.so/docs/install/#disk=apple-j274) | t8103 | j274 |
| Mac mini | M2 | [Mac14,3](https://tilo.so/docs/install/#disk=apple-j473) | t8112 | j473 |
| Mac mini | M2 Pro | [Mac14,12](https://tilo.so/docs/install/#disk=apple-j474s) | t6020 | j474s |
| Mac Studio | M1 Max | [Mac13,1](https://tilo.so/docs/install/#disk=apple-j375c) | t6001 | j375c |
| Mac Studio | M1 Ultra | [Mac13,2](https://tilo.so/docs/install/#disk=apple-j375d) | t6002 | j375d |
| Mac Studio | M2 Max | [Mac14,13](https://tilo.so/docs/install/#disk=apple-j475c) | t6021 | j475c |
| Mac Studio | M2 Ultra | [Mac14,14](https://tilo.so/docs/install/#disk=apple-j475d) | t6022 | j475d |
| Mac Pro | M2 Ultra | [Mac14,8](https://tilo.so/docs/install/#disk=apple-j180d) | t6022 | j180d |

### M3 development profiles

The iMac and base M3 MacBook Pro use I²C for USB power delivery. The other
laptops use SPMI and need the SN201202x driver in early boot. The development kernel
adds the [Asahi M3 reference trees](https://github.com/AsahiLinux/linux/tree/6ba0637d1ed9a2e3639dd3fc9eca6cd0483a6434/arch/arm64/boot/dts/apple)
and [Type-C PHY driver](https://github.com/AsahiLinux/linux/blob/6ba0637d1ed9a2e3639dd3fc9eca6cd0483a6434/drivers/phy/apple/atc.c)
to the same 16 KiB build. The paired boot environment must supply a device
tree with working USB ports. A profile alone does not establish physical
boot or recovery.

| Model | Chip | Model Identifier | SoC | Board ID |
| --- | --- | --- | --- | --- |
| iMac 24″, two ports | M3 | [Mac15,4](https://tilo.so/docs/install/#disk=apple-j433) | t8122 | j433 |
| iMac 24″, four ports | M3 | [Mac15,5](https://tilo.so/docs/install/#disk=apple-j434) | t8122 | j434 |
| MacBook Pro 14″ | M3 | [Mac15,3](https://tilo.so/docs/install/#disk=apple-j504) | t8122 | j504 |
| MacBook Air 13″ | M3 | [Mac15,12](https://tilo.so/docs/install/#disk=apple-j613) | t8122 | j613 |
| MacBook Air 15″ | M3 | [Mac15,13](https://tilo.so/docs/install/#disk=apple-j615) | t8122 | j615 |
| MacBook Pro 14″ | M3 Pro | [Mac15,6](https://tilo.so/docs/install/#disk=apple-j514s) | t6030 | j514s |
| MacBook Pro 16″ | M3 Pro | [Mac15,7](https://tilo.so/docs/install/#disk=apple-j516s) | t6030 | j516s |
| MacBook Pro 14″ | M3 Max | [Mac15,8](https://tilo.so/docs/install/#disk=apple-j514c) | t6031 | j514c |
| MacBook Pro 16″ | M3 Max | [Mac15,9](https://tilo.so/docs/install/#disk=apple-j516c) | t6031 | j516c |
| MacBook Pro 14″ | M3 Max | [Mac15,10](https://tilo.so/docs/install/#disk=apple-j514m) | t6034 | j514m |
| MacBook Pro 16″ | M3 Max | [Mac15,11](https://tilo.so/docs/install/#disk=apple-j516m) | t6034 | j516m |

The two M3 Max variants of each size require different disks. Check the
[exact Model Identifier](https://asahilinux.org/docs/hw/devices/device-list/).

### Mac Studio development profiles

| Mac Studio | Model Identifier | SoC | Board |
| --- | --- | --- | --- |
| M3 Ultra | [Mac15,14](https://tilo.so/docs/install/#disk=apple-j575d) | t6032 | j575d |
| M4 Max | [Mac16,9](https://tilo.so/docs/install/#disk=apple-j575c) | t6041 | j575c |

For hardware testing, connect the external disk directly to a rear USB-A
port. The [M3 Ultra](https://github.com/AsahiLinux/linux/blob/bd1986180244329d2041ba4b4c46e7bed4fe2c06/arch/arm64/boot/dts/apple/t6032-j575d.dts)
and [M4 Max](https://github.com/AsahiLinux/linux/blob/bd1986180244329d2041ba4b4c46e7bed4fe2c06/arch/arm64/boot/dts/apple/t6041-j575c.dts)
trees enable the xHCI controller on PCIe port 3. The check follows bus 4
to its enabled DART memory mapper. Only a physical Mac can show whether
the paired boot environment exposes that controller and Linux can mount
the disk. USB-C boot is unverified.

### Base M4 development profiles

These six profiles use the [Asahi 7.3.10-1 reference trees](https://github.com/AsahiLinux/linux/tree/bd1986180244329d2041ba4b4c46e7bed4fe2c06/arch/arm64/boot/dts/apple)
to check the connections between the USB controller, PHY and SPMI power
controller. The paired bootloader still needs to provide those connections
on the actual Mac. The VM cannot test them or prove the internal keyboard,
display or recovery works.
Do not substitute a profile for another Mac.

| Mac | Model Identifier | SoC | Board |
| --- | --- | --- | --- |
| MacBook Pro 14″ | [Mac16,1](https://tilo.so/docs/install/#disk=apple-j604) | t8132 | j604 |
| iMac 24″, two ports | [Mac16,2](https://tilo.so/docs/install/#disk=apple-j623) | t8132 | j623 |
| iMac 24″, four ports | [Mac16,3](https://tilo.so/docs/install/#disk=apple-j624) | t8132 | j624 |
| Mac mini | [Mac16,10](https://tilo.so/docs/install/#disk=apple-j773g) | t8132 | j773g |
| MacBook Air 13″ | [Mac16,12](https://tilo.so/docs/install/#disk=apple-j713) | t8132 | j713 |
| MacBook Air 15″ | [Mac16,13](https://tilo.so/docs/install/#disk=apple-j715) | t8132 | j715 |

The output
`target/kernel-apple-16k/image.oci.tar` contains an RPM repository.
Do not flash it to a disk.

### M4 Macs without a test disk

Imager recognizes these [Mac models](https://asahilinux.org/docs/hw/devices/device-list/).
Scan the QR code or open the Model Identifier below to check availability.
Keep macOS and the current disk layout. Do not use the base M4 Mac mini
disk on the M4 Pro model. The Mac Studio M4 Max disk uses a rear USB-A controller
that the MacBook Pro does not have.

| Mac | Chip | Model Identifier | Board |
| --- | --- | --- | --- |
| Mac mini | M4 Pro | [Mac16,11](https://tilo.so/docs/install/#mac=Mac16,11) | j773s |
| MacBook Pro 14″ | M4 Pro | [Mac16,8](https://tilo.so/docs/install/#mac=Mac16,8) | j614s |
| MacBook Pro 16″ | M4 Pro | [Mac16,7](https://tilo.so/docs/install/#mac=Mac16,7) | j616s |
| MacBook Pro 14″ | M4 Max | [Mac16,6](https://tilo.so/docs/install/#mac=Mac16,6) | j614c |
| MacBook Pro 16″ | M4 Max | [Mac16,5](https://tilo.so/docs/install/#mac=Mac16,5) | j616c |

### Mac external development disks

**Use these disks only for isolated hardware tests.** They are unsigned,
unencrypted and have a shared development account. They require an
existing paired boot environment on the Mac. They cannot prepare a Mac from
macOS or replace its recovery system.

For a model with a published development disk, follow
[Download a development disk](#download-a-development-disk) using
the exact board ID from the table. For example, the M1 Mac
mini uses `board=apple-j274`. A missing download means that channel has
no complete build available. Never substitute a different Mac's disk.

### Build a Mac disk with t

Set `model` to the board ID above. This example uses an M1 Mac mini.

```sh
model=j274
t outputs "os-apple-usb-$model" --to ../apple-disks
cd "../apple-disks/target/os/aarch64/apple-usb/$model"
sha256sum -c SHA256SUMS
zstd -d --sparse "tilo-dev-apple-$model.img.zst"
sha256sum -c "tilo-dev-apple-$model.img.sha256"
```

Stop if either checksum fails. The `.img.zst` expands to a 64 GiB disk.
Writing it erases the destination.
Use only a spare external SSD larger than 64 GiB and disposable data.

All models reuse the ARM64 packages and desktop programs. The kernel,
system, trust and developer packages build together with the 16 KiB kernel
while the desktop compiles. Each model then gets its own hardware profile
and sealed filesystem. Before compression the exporter reads the installed
EFI entry, checks its deployment against the unified kernel image (UKI),
checks the sealed `tilo.hardware` argument against the requested model,
compares the embedded kernel with the tested kernel and rejects a static
device tree. Run `t test os-board-usb-boot` to exercise those checks on
small disk fixtures without compiling the OS.

### MacBook keyboard and trackpad

Bring a USB keyboard and mouse. The [Apple-only driver source](../kernel/apple-input/source.sh)
uses the SPI and DockChannel input drivers from [Asahi Linux](https://github.com/AsahiLinux/linux/tree/6ba0637d1ed9a2e3639dd3fc9eca6cd0483a6434/drivers/hid).
The M1 MacBook profiles request the SPI transport at early boot. The M2
and M3 MacBooks above request DockChannel and its RTKit helper. The installed bootloader
must supply a device tree describing the input hardware. A trackpad may
also need firmware from the paired installation.

On each laptop, check the internal keyboard at the first prompt, then test
pointer movement, click, scrolling and input after suspend. Record whether
external input was needed. A successful QEMU boot cannot answer those questions.

### Local assembly

To assemble a local development image for the M1 Mac mini on an ARM64 build
host, use a fresh target directory and the extracted kernel repository.

```sh
bash tools/ci/build-os.sh --target ../j274-build \
  --kernel-ref ../apple-build/target/kernel-apple-16k board apple-j274
```

This uses local development trust. The repository has no release signature.
All these profiles require 16 KiB pages at image preparation and when
resolving a subsequent kernel. Plan for external storage and a USB keyboard.
Internal storage and built-in laptop input have not been verified.

QEMU cannot validate a Mac's boot chain, display, input, storage or recovery.
On hardware, [m1n1 and U-Boot](https://asahilinux.org/docs/alt/boot-process-guide/)
pass a device tree populated for that machine. Preserve it by leaving the
UKI's static device tree empty. Keep the paired system partition and its
bootloader intact. Each model still needs firmware and driver validation
and a real install and recovery test before it can be offered in Imager.

## Choosing an image

Start with the exact model and board revision. For example, the Yoga Slim 7x
profile selects a device tree for Lenovo 83ED. Another Snapdragon X Elite laptop
can run the same ARM64 programs and still need a different boot image.

Check [the layer definitions](../image/layers.toml) for `release_boards` to see
which profiles have a dedicated release build. The
[Snapdragon release targets](../../docs/release-pipeline.md#snapdragon-laptop-releases-and-updates)
list the two ThinkPad panels separately. Never substitute one for the other.
A profile alone tells you how
to build for a machine. Before recommending an install, verify the published
image and test boot, installation, recovery and updates on that model.
The [build diagram](../../docs/release-pipeline.md#how-a-source-change-reaches-a-disk)
shows where the hardware files enter the image.

### Download a development disk

These disks let you test Tilo from removable storage. Physical installation
and recovery are unverified. The disks are **unsigned and unencrypted**,
with a shared test account. Use an isolated network and disposable data.
Keep your working system and recovery media intact.

**Apple silicon Macs** need a boot environment already paired to this
Mac with m1n1 and U-Boot, a spare external SSD of at least 128 GB, and
external USB input. Match the [Model Identifier](#apple-silicon-development)
before choosing a disk. Only use a channel that has been published for
that exact model. If you only have macOS, stop here.

**Snapdragon X Elite laptops** need a spare external USB SSD of at least
128 GB for a 64 GiB disk. Check the exact model before you download.

| Laptop | Set `board` to |
| --- | --- |
| [Yoga Slim 7x, model 83ED](https://tilo.so/docs/install/#disk=lenovo-83ed) | `lenovo-83ed` |
| [ThinkPad T14s Gen 6, 21N1 with LCD](https://tilo.so/docs/install/#disk=lenovo-21n1-lcd) | `lenovo-21n1-lcd` |
| [ThinkPad T14s Gen 6, 21N1 with OLED](https://tilo.so/docs/install/#disk=lenovo-21n1-oled) | `lenovo-21n1-oled` |
| [Dell XPS 13, model 9345](https://tilo.so/docs/install/#disk=dell-xps13-9345) | `dell-xps13-9345` |

Check the [ThinkPad display](#thinkpad-t14s-gen-6-with-snapdragon-x-elite)
in the order details. The model number alone cannot distinguish LCD from OLED.

**Single-board computers** need a spare microSD card of at least 32 GB for
a 16 GiB disk. Set `board` to the profile in the matching table.

- [Raspberry Pi 4B, 400, CM4 Lite or 5](#raspberry-pi-4b-400-compute-module-4-and-pi-5)
  with at least 4 GB of RAM. On Pi 5, confirm the processor revision first.
  On CM4, use the official IO Board and a Lite module without eMMC.
- [Orange Pi 3B](#orange-pi-3b). Check the v1.1 or v2.1 marking on the board.
- [Hardkernel ODROID-M1S](#hardkernel-odroid-m1s). Check for the S on the board.
- [PINE64 Quartz64 Model A and Model B](#pine64-quartz64). Check the model letter before writing a card.
- [SOQuartz and Radxa CM3](#soquartz-and-radxa-cm3). Match both the module and the carrier.
- [Radxa ROCK 3C, ZERO 3E and ZERO 3W](#radxa-rock-3c-zero-3e-and-zero-3w). Check the letters printed on the board.
- [Orange Pi 5, Radxa ROCK 5, NanoPi R6C and R6S, NanoPC-T6, ODROID-M2 and ArmSoM Sige7](#rockchip-rk3588-family).
  Match the suffix exactly. The Orange Pi 5B and ROCK 5B+ are different boards.

In a new empty directory on Linux, set `board` to the matching profile.
For example, run `board=orangepi-3b-v2-1` for the v2.1 board. Then run this
block in Bash with curl, awk, zstd and GNU coreutils installed. The commands select
the newest complete download. Allow space for the archive and expanded image.
On filesystems that support sparse files, `--sparse` skips writing empty
blocks. Your destination drive still needs to fit the full image.

```bash
(
  set -eu
  base="https://code.tilo.so/api/packages/tilo/generic/tilo-vm-disk-latest/aarch64-${board:?choose a board first}"
  image="tilo-dev-$board.img"
  newest=0
  for url in "$base" "$base-alt"; do
    status=$(curl -sS --retry 3 -o generation -w '%{http_code}' "$url/generation")
    [[ $status != 404 ]] || continue
    [[ $status == 200 && $(<generation) =~ ^([1-9][0-9]{0,14})\ ([0-9a-f]{40})$ ]] || exit 1
    if (( BASH_REMATCH[1] > newest )); then
      newest=${BASH_REMATCH[1]}
      base=$url
    fi
  done
  curl -fsSL --retry 3 -o revision "$base/revision"
  for file in SHA256SUMS "$image.sha256" "$image.zst"; do
    curl -fSL -o "$file" "$base/$file"
  done
  current=$(curl -fsSL "$base/revision")
  [[ $current == "$(<revision)" ]] || { echo "Build changed. Start again."; exit 1; }
  for file in revision "$image.sha256" "$image.zst"; do
    awk -v name="$file" '$2 == name { print }' SHA256SUMS | sha256sum --check
  done
  zstd -d --sparse "$image.zst"
  sha256sum --check "$image.sha256"
)
```

Look for `OK` next to the revision, the two downloaded image files and
the expanded `.img`. **Stop if any are missing or a step fails.** A build
might have changed during the download. Start again in a fresh directory.
Checksums detect damage. They cannot prove who made a disk. The SD card
packages also list bootloader sources and licenses in `SHA256SUMS`.

In your disk writer select the expanded `.img` and verify the destination
by model and capacity. **Writing erases the whole drive.** Never select
the internal drive. The `.qcow2` file is for virtual disk tools.

### Start from the test disk and get back to your system

Before restarting, open the startup guide on your phone. Scan the QR code
after checking the download on the website, or print the matching URL in
the shell where you set `board`.

```sh
printf 'https://tilo.so/docs/install/#startup=%s\n' "$board"
```

Check that the heading matches your hardware. Choose **Save offline** to
keep the directions if you lose your connection. The link identifies only
the model. It carries no proof that the image passed a checksum check.

| Device | Start Tilo once |
| --- | --- |
| Apple silicon Mac | Shut down and connect the SSD. Hold the power button until startup options load. Select the Linux installation already paired with this Mac and click **Continue**. |
| Yoga Slim 7x 83ED | With the laptop off and the SSD connected, press the recessed **Novo** button on the underside. Open **Boot Menu** and select the SSD. |
| ThinkPad T14s Gen 6 21N1 | Connect the SSD and turn on the laptop. Press **F12** at the Lenovo logo and select the SSD. |
| Dell XPS 13 9345 | Connect the SSD and turn on the laptop. Press **F12** at the Dell logo and select the SSD. |
| Single-board computer | Disconnect power before swapping cards. Keep the original card for recovery. On Orange Pi 3B v2.1, connect Ethernet for time sync first. Insert the test card and power on. |

**At the Tilo sign-in screen**, select `tester` and enter `tilo` on a
[standard development disk](../account.env). This shared account has
administrator access. Use a test identity, skip personal accounts and
imports, and leave internal drives untouched.

**Orange Pi 3B v2.1** starts a session automatically after the clock
synchronizes. Use an isolated network that allows time sync. A fully
offline board can keep waiting. On both 3B revisions the monitor stays
dark during U-Boot. On v1.1, use a keyboard at the sign-in screen.

If the SSD is missing or startup fails, leave firmware security settings
and the permanent boot order alone. If your usual Linux desktop opens on
a Mac, stop there. Keep the internal drive and Recovery intact.

**To return**, shut down and unplug the SSD. On a Mac, hold the power
button for startup options again and choose macOS. On a Snapdragon laptop,
start Windows normally. On a board, disconnect power and put the original
card back before powering on. If the usual system fails to start, stop.
Do not erase or reformat any drive.

## Defining a hardware profile

Add `os/hardware/profiles/<id>.json`, following the validated schema:

```json
{
  "schema_version": 2,
  "id": "example-board",
  "architecture": "aarch64",
  "devicetree": "vendor/example-board.dtb",
  "system_firmware": ["vendor/display-microcode.bin"],
  "firmware": {"radio.bin": "vendor/example-board/radio.bin"}
}
```

`architecture` is `aarch64` or `x86_64` and must match the native builder and
installed kernel. `devicetree` names a file relative to that kernel's `dtb/`
directory; it is `null` for ACPI or firmware-provided device descriptions.
Only ARM64 profiles may embed a DTB. `system_firmware` lists firmware already
installed from the reviewed distro RPM snapshot that must also be present in
the initramfs. It is separate from board-local OEM inputs and is never copied
from the local firmware artifact. Definitions use the logical kernel-requested
name; the preparer accepts exactly one installed representation: uncompressed,
XZ, or Zstandard. Version 1 definitions remain supported and have an empty
system-firmware list. `firmware` maps local input basenames
to unique paths under `/usr/lib/firmware/`; an empty mapping needs no local
firmware manifest. Paths cannot be absolute, traverse directories, or contain
shell metacharacters. Unknown fields and unsupported architectures fail.
The optional `always_on` (version 2, default `false`) marks a board that is
an always-on host rather than a personal computer; see the Orange Pi below.
The optional `firmware_exclude` (version 2) names Fedora firmware RPMs the
board layer removes (`os/dev/install-board-layer.sh`) because the board has no
such hardware. Only packages in `FIRMWARE_PACKAGE_TREES`
(`os/dev/hardware_profile.py`) are accepted, and a package whose firmware
subtree the definition's own `system_firmware` or `firmware` names is refused.
Generic images keep every package. lenovo-83ed drops about 190 MB this way.
The optional `kernel_args` (version 2) lists kernel arguments the board
needs, one unquoted token each. The preparer writes them to
`/usr/lib/bootc/kargs.d/10-hardware-profile.toml`, after the image's own
drop-ins, so they are sealed into the UKI command line and a console named
there is the last `console=`, which the kernel makes `/dev/console`.
The optional `internal_keyboards` (version 2) names built-in I2C or SPI
keyboards libinput must treat as internal; see the Lenovo keyboard section.
The optional `dmi` (version 2) names a firmware-described board's DMI system
identity, `{"sys_vendor": ..., "product_name": ...}`, as `/sys/class/dmi/id`
reports it. It is only for a board with `"devicetree": null` and is refused
beside a device tree, which already names the model; see the handheld
section.
The optional `hardening_defaults` (version 2) lists the hardening actions a
board accepts by default, as `{"action": ..., "driver": ...}` pairs. It is
only for a board whose kernel cannot deliver the feature an action removes,
which is why the driver that would have to be built in is named beside it:
a board relaxing hardening without the feature behind it would be a hole
opened for nothing. The accepted actions and the options each may name are in
`HARDENING_ACTIONS` (`os/dev/hardware_profile.py`); see the handset section.

The reviewed definition is copied into the immutable rootfs beside the
generated profile. The UKI builder checks both files' ownership and permissions,
their matching identity and architecture, and the exact kernel-specific DTB
path and hash. Adding a board does not add a new branch to the UKI builder.

### External storage on Snapdragon X laptops

An external disk can disappear between the firmware loading Tilo and Linux
mounting the root filesystem. The Snapdragon X profiles require the USB host,
port and storage drivers at that point, including both USB mass storage and
UAS for SSD enclosures. The image build checks the installed kernel and reads
back the initramfs. A driver can be built in or shipped in the initramfs.

For a new model, trace each enabled USB port in the packaged device tree.
Check its PHY, repeater and Type-C switch against that kernel’s module aliases.
The Yoga Slim 7x and ThinkPad T14s have different port hardware. Before claiming
support, cold boot from each port on the laptop and confirm the external disk
remains the root device after startup. Leave the internal Windows disk intact.

#### Build a development disk for a spare SSD

These are unencrypted development systems with a shared test account. Use
disposable data and an isolated network. They do not install Tilo onto the
laptop. Only try one if you can identify the exact model and panel.

| Laptop | Board |
| --- | --- |
| [Lenovo Yoga Slim 7x, 83ED](https://tilo.so/docs/install/#disk=lenovo-83ed) | `lenovo-83ed` |
| [Lenovo ThinkPad T14s Gen 6, 21N1 LCD](https://tilo.so/docs/install/#disk=lenovo-21n1-lcd) | `lenovo-21n1-lcd` |
| [Lenovo ThinkPad T14s Gen 6, 21N1 OLED](https://tilo.so/docs/install/#disk=lenovo-21n1-oled) | `lenovo-21n1-oled` |
| [Dell XPS 13 9345](https://tilo.so/docs/install/#disk=dell-xps13-9345) | `dell-xps13-9345` |

For example, for the ThinkPad with an LCD, use a fresh output directory and run

```sh
board=lenovo-21n1-lcd
t outputs "os-board-usb-$board" --to ./laptop-build
cd "laptop-build/target/publish/os-board-usb/$board"
sha256sum -c SHA256SUMS
zstd -d --sparse "tilo-dev-$board.img.zst"
sha256sum -c "tilo-dev-$board.img.sha256"
```

Allow 64 GiB for the expanded disk plus space for the archive. The export
checks the ARM64 fallback bootloader and compares the device tree embedded
in the installed kernel image with the selected model's tree in the kernel
build. The checksums detect corruption after export.

Writing the image **erases the entire destination**. Use a spare external
SSD of at least 64 GiB (a drive sold as 64 GB is too small). Confirm the
drive's model and serial number before writing. Use the one-time firmware
boot menu. If the firmware refuses the development image, leave its security
settings in place and return to Windows.

### Lenovo Yoga Slim 7x

The first registered profile, `lenovo-83ed`, describes the Lenovo Yoga Slim 7x.
Its kernel must supply `dtb/qcom/x1e80100-lenovo-yoga-slim7x.dtb`.
Older MSM kernels request `a740_sqe.fw`; the installed 7.2.7 kernel requests
`gen70500_sqe.fw`, `gen70500_gmu.bin`, and the X1E80100-specific
`gen70500_zap.mbn`. The profile includes both generations' distro firmware
in the initramfs. A physical first boot showed that checking only the older
filename allowed the newer GPU's firmware request to fail before the encrypted
root was available. Firmware presence must follow the actual kernel requests.

The 83ED's TPM is Microsoft Pluton. Windows reaches it through a TCG CRB
window that the `qcom.tz.mssecapp` TrustZone app reports and services (ACPI
TPM2 start method 14). Tilo's kernel drives it the same way with
`tpm_qcom_mssec` (`os/kernel/patches/0016` and `0017`), built in. The driver
binds when TrustZone reports a TPM type other than a discrete or Qualcomm
firmware TPM.

`systemd-tpm2-generator` sees the firmware's TPM event log and, by default,
makes `sysinit.target` wait for `/dev/tpm0` and `/dev/tpmrm0` until the 45
second device timeout, once in the initrd and again after switch-root. Before
the driver existed, that held the splash for a minute and a half after the disk
was unlocked on a physical first boot. The built-in driver now creates the
device before systemd starts. The profile still sets `systemd.tpm2_wait=0`, so
a firmware whose mssecapp refuses the TPM costs nothing at boot. Boards whose
TPM driver is a module (an I2C or SPI TPM) still need the wait, so it stays on
everywhere else.

### Dell XPS 13 9345 with Snapdragon X Elite

Check **System Model** in Windows System Information. Only the **9345** is
covered by this development profile. The XPS 13 9340 uses a different
processor. [Download the development disk](#download-a-development-disk)
to test from a spare external SSD. Keep Windows and its recovery partitions
intact. There is no public installer for the 9345.

Run `t test os-board-size-dell-xps13-9345` to build and check the development
disk. It uses the kernel’s [XPS 13 9345 device tree](https://github.com/torvalds/linux/blob/master/arch/arm64/boot/dts/qcom/x1e80100-dell-xps13-9345.dts)
and the Dell GPU, DSP and audio topology files in the pinned Fedora
`qcom-firmware` package. The Iris video decoder requests
`qcom/x1e80100/dell/xps13-9345/qcvss8380.mbn`, which that package lacks.
Hardware video decoding is unavailable. Do not substitute another laptop’s
firmware.

Before offering installation, verify the panel, keyboard and touchpad at
unlock, NVMe, Wi-Fi, audio, battery, suspend, updates and recovery on the
physical laptop.

### ThinkPad T14s Gen 6 with Snapdragon X Elite

Check the machine type and the installed panel before choosing a development
image. These profiles target Lenovo **21N1** with the X1E-78-100. The
[LCD](https://github.com/torvalds/linux/blob/master/arch/arm64/boot/dts/qcom/x1e78100-lenovo-thinkpad-t14s.dts)
and [OLED](https://github.com/torvalds/linux/blob/master/arch/arm64/boot/dts/qcom/x1e78100-lenovo-thinkpad-t14s-oled.dts)
panels use different device trees. If the panel is unknown, confirm the part
with Lenovo before preparing a disk. Do not use these images on the X13s,
the Intel or AMD models, or the Yoga Slim 7x.

| Panel | Build and check the development disk | Kernel tree under `qcom/` |
| --- | --- | --- |
| LCD | `t test os-board-size-lenovo-21n1-lcd` | `x1e78100-lenovo-thinkpad-t14s.dtb` |
| OLED | `t test os-board-size-lenovo-21n1-oled` | `x1e78100-lenovo-thinkpad-t14s-oled.dtb` |

Both builds use the pinned Fedora `qcom-firmware` package for the GPU,
the six firmware files under `qcom/x1e80100/LENOVO/21N1/` named by the
kernel trees, and the T14s audio topology. Fedora links the T14s topology
name to `X1E80100-Romulus-tplg.bin`. The profiles name that regular file
directly for the initramfs. The installed RPM keeps the aliases for the
audio driver. The board build checks the
embedded controller and I²C keyboard drivers before sealing the image.
It does not apply the Yoga keyboard or Wi-Fi quirks.

These are development targets. Neither panel has a verified public installer.
Before offering installation, verify the boot screen and brightness on the
actual panel, keyboard input at unlock, NVMe, wireless, battery reporting,
audio, suspend and recovery on each model. Keep the original system intact.

### Every board says what it keeps

A hang leaves nothing behind unless the board was set up to record it, so each
schema-2 definition carries a `crash_report` naming three things:

- `storage` - where the kernel's record of a panic goes. `ramoops` is a region
  the board's device tree reserves, `block` a reserved region on a block
  device (pstore/blk), `efi-variable` firmware variables (which wear, and are
  the last resort), and `none` a board that keeps no record. Only a
  device-tree board can claim `ramoops` or `block`, because it is the device
  tree that reserves the memory.
- `watchdog` - what resets a machine that stops responding: `hardware` for a
  watchdog built into the SoC, `module` for a driver the board installs (which
  must then be in `boot_modules`, so it reaches the initramfs), and `none`.
- `lockup` - what panics first when a CPU stops: `buddy` for ARM64's detector,
  `nmi` for the perf detector x86 uses, and `none` for a board whose stuck CPU
  only logs.

The declaration is held to the board's own kernel arguments: a board may name
a watchdog or a detector only when its command line sets one, and a board that
says it resets nothing or panics from nothing may not carry the arguments that
would. `hardware_profile.py` and its Rust mirror enforce this at image build,
so a board cannot claim a watchdog it never feeds or a detector it never
enables. A board that keeps no record says so rather than leaving it out.
Schema-1 definitions predate the field and are still accepted unchanged.

### Lenovo 83ED crash evidence

The 83ED has reset itself with nothing in the journal: journald writes to disk
every few minutes, so a reset loses the last of the log. The kernel keeps its
console log, and any oops or panic dump, in a 2 MiB ramoops region at
`0xc00000000` that its device tree reserves (`os/kernel/patches/0021`). The
region survives a warm reset. On the next boot `systemd-pstore` moves the
records into the journal of that boot; read them with
`journalctl -b 0 -u systemd-pstore -o verbose`.
`tilo-pstore-console.service` raises the console log level once userspace runs,
because `loglevel=3` would otherwise keep everything below critical out of the
record.

A hang has to become a panic to leave stacks there. The profile's kernel
arguments do that:

- `systemd.watchdog_sec=30` makes systemd feed the SoC's SBSA watchdog.
  Without it the watchdog is never started, and a hard hang freezes the machine
  for good.
- `sbsa_gwdt.action=1` panics at the watchdog's first stage, 30 s without a
  feed. The second stage resets the machine 30 s after that.
- `softlockup_panic=1` and `nmi_watchdog=panic` (the buddy detector, see
  `aarch64.config`) panic on a stuck CPU, which freezes the machine anyway.

A task stuck in uninterruptible sleep for two minutes is only reported, with
its stack, in the journal and the console record. On a working machine that is
usually slow disk or network I/O, and rebooting would lose the work.

A reset that the firmware, hypervisor or PMIC triggers runs no kernel code. It
leaves only the console log, which now has every message up to the reset.

## Snapdragon development with a driver export

These profiles are for image developers. There is no public installer or
verified boot on these laptops yet. Keep Windows and its recovery partitions.
A processor name alone cannot select the right panel, storage or firmware.

| Laptop | Profile |
| --- | --- |
| ASUS Vivobook S 15 (S5507QA) | [`x1e80100-asus-vivobook-s15`](https://tilo.so/docs/install/#firmware=x1e80100-asus-vivobook-s15) |
| ASUS Zenbook A14 (UX3407RA) | [`x1e80100-asus-zenbook-a14`](https://tilo.so/docs/install/#firmware=x1e80100-asus-zenbook-a14) |
| Dell Inspiron 14 Plus 7441 | [`x1e80100-dell-inspiron-14-plus-7441`](https://tilo.so/docs/install/#firmware=x1e80100-dell-inspiron-14-plus-7441) |
| Dell Latitude 7455 | [`x1e80100-dell-latitude-7455`](https://tilo.so/docs/install/#firmware=x1e80100-dell-latitude-7455) |
| HP EliteBook Ultra G1q | [`x1e80100-hp-elitebook-ultra-g1q`](https://tilo.so/docs/install/#firmware=x1e80100-hp-elitebook-ultra-g1q) |
| HP OmniBook X 14-fe0 | [`x1e80100-hp-omnibook-x14`](https://tilo.so/docs/install/#firmware=x1e80100-hp-omnibook-x14) |
| Medion SPRCHRGD 14 S1 | [`x1e80100-medion-sprchrgd-14-s1`](https://tilo.so/docs/install/#firmware=x1e80100-medion-sprchrgd-14-s1) |
| Microsoft Surface Laptop 7, 13.8″ | [`x1e80100-microsoft-romulus13`](https://tilo.so/docs/install/#firmware=x1e80100-microsoft-romulus13) |
| Microsoft Surface Laptop 7, 15″ | [`x1e80100-microsoft-romulus15`](https://tilo.so/docs/install/#firmware=x1e80100-microsoft-romulus15) |
| Microsoft Surface Pro 11, OLED only | [`x1e80100-microsoft-denali-oled`](https://tilo.so/docs/install/#firmware=x1e80100-microsoft-denali-oled) |

The 7.2.10 kernel carries these device trees. The two Surface Laptop sizes
share firmware filenames but need different trees. The Surface Pro OLED
needs `adsp_dtb.mbn` and `cdsp_dtb.mbn` in place of the Laptop’s
`adsp_dtbs.elf` and `cdsp_dtbs.elf`. The Surface profiles include the
Surface Aggregator and HID drivers. Bring a USB keyboard and mouse for
recovery. The pinned firmware package lacks matching audio topology files
for the EliteBook, Medion and Surface Pro OLED. Leave audio unqualified.

### Collect firmware on the laptop

Choose the exact model in the table, including screen size and panel.
Keep the files and the resulting image private.

On Windows, the collector checks the laptop before reading drivers, even
when you choose a folder with `--source`. On ASUS, Dell, HP and Medion
laptops it compares **System Manufacturer** and **System Model** with the
selected profile. If they disagree, open **System Information** and choose
the matching collector. If the model is unknown, stop. The driver filenames
can be identical on different laptops. The collector keeps the Windows
model strings out of the firmware folder.

On Surface, the collector checks the
[system SKU](https://learn.microsoft.com/surface/surface-system-sku-reference)
before reading drivers. If the size differs, choose the size Windows
reports. If Windows can’t identify the model, open System Information and check
**System SKU**. Surface Pro 11 owners must still confirm the OLED panel.
The SKU doesn’t distinguish LCD from OLED. When processing an export on
Linux, check the source laptop and panel yourself.

On the laptop, open the [model picker](https://tilo.so/docs/install/), choose
your laptop and expand **Building a test image?** Download the collector into
an empty private folder outside any cloud sync service. It contains Python
source code and a list of filenames, with no firmware.

You can also build the same collector from the linked Tilo revision on your
private ARM64 builder. Set the profile there for the build steps below.
For example, for a Latitude 7455, run

```sh
export TILO_HARDWARE_PROFILE=x1e80100-dell-latitude-7455
python3 os/dev/stage_board_firmware.py "$TILO_HARDWARE_PROFILE" --collector --output-dir ..
sha256sum "../collect-$TILO_HARDWARE_PROFILE.pyz"
```

If you built your own collector, copy the resulting archive to the laptop.
The commands below use the Latitude example. Substitute your exact filename.

With Python 3.11 or later installed, open a regular PowerShell window in that
folder. Compare the hash with your own build or the one shown for your model.

```powershell
Get-FileHash .\collect-x1e80100-dell-latitude-7455.pyz -Algorithm SHA256
```

If the hashes differ, stop. Otherwise run

```powershell
py -3 -I .\collect-x1e80100-dell-latitude-7455.pyz
```

The collector asks Windows which [drivers belong to devices present on the
laptop](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/devpkey-device-driverinfpath).
It looks up their [Driver Store folders](https://learn.microsoft.com/en-us/windows/win32/api/setupapi/nf-setupapi-setupgetinfdriverstorelocationw)
and ignores older packages kept for rollback. It never updates a driver.
If a required file is missing or two packages disagree, it stops.

On success, the collector writes the selected firmware and `manifest.json`
beside it in a folder named after the profile. Nothing is uploaded.
On the builder, put **only that folder** beside the Tilo checkout in a
private directory. For example, if the checkout is `~/private/tilo`, put
the Latitude folder at `~/private/x1e80100-dell-latitude-7455`. Keep both
outside synced folders. The builder verifies the profile and SHA-256 hashes
before compiling. Only the board assembly step mounts the folder, read-only.

To continue on Linux, choose **Copy setup link** under **Collect firmware
on Windows**. The link carries just the model profile. Transfer the folder
separately. On the builder, open the link and check the laptop name and
panel. Choose **View command** to review the Bash command, then **Copy build
command**. Run it from the root of a clean Tilo checkout with the
[build tools](#build-a-private-external-ssd-image) installed. It prints the
output directory after verifying the archive. Keep the checksums with the
archive. No drive is written.

### If collection stops

If Windows cannot list the drivers, denies access or reports missing files, use
[PnPUtil](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/pnputil-command-syntax#export-driver)
in an elevated PowerShell window to export drivers to a new private folder.

```powershell
$destination = New-Item -ItemType Directory -Path "$env:USERPROFILE\TiloDrivers" -ErrorAction Stop
pnputil.exe /export-driver * $destination.FullName
if ($LASTEXITCODE -ne 0) { throw "Driver export failed. Stop here." }
```

Return to the regular window in the collector folder. Run the same
collector with `--source "$env:USERPROFILE\TiloDrivers"` added. Keep the
full export on the laptop.

If several versions conflict, the collector lists the affected files and
their folders. Check the driver release on this laptop. Select the matching
folders together by repeating `--source` once per folder. For example, replace
the two paths below with the folders that cover all the requested files.

```powershell
py -3 -I .\collect-x1e80100-dell-latitude-7455.pyz --source "C:\path\to\audio" --source "C:\path\to\other"
```

Keep each DSP and its device tree in the same selection. With `--source`,
the collector checks for conflicting copies only in the folders you name.
It cannot check an export against the installed drivers. If you're
unsure which folders match, stop before building an image.

If you already have a private export on the builder, skip the collector
and run `python3 os/dev/stage_board_firmware.py "$TILO_HARDWARE_PROFILE" /path/to/export --output-dir ..`.

### Build a private external SSD image

Use a clean checkout and a fresh, private build directory on the ARM64
machine. The builder needs loop devices, `qemu-img`, `sfdisk`, `mcopy` and
`zstd` in addition to the [usual tools](../../docs/release-pipeline.md#building-the-os-on-one-machine).
If you used the setup link, skip the build below and use the printed
directory for verification and unpacking. Otherwise set
`TILO_HARDWARE_PROFILE` to the exact profile from the table.

```sh
build=$(mktemp -d "../build-${TILO_HARDWARE_PROFILE:?choose a laptop profile}.XXXXXXXX") &&
  bash tools/ci/build-os.sh --target "$build" --firmware-dir "../$TILO_HARDWARE_PROFILE" \
    board-usb "$TILO_HARDWARE_PROFILE" &&
  realpath "$build/publish/os-board-usb/$TILO_HARDWARE_PROFILE"
```

The builder checks the driver hashes before compiling and again when
assembling the image. It reads back the ARM64 bootloader, boot entry and
embedded device tree and compares the tree with the kernel layer. It leaves
a compressed disk and checksums locally. No drive is written.

Open a terminal in the printed directory. Its name is the laptop profile.
Verify both the archive and the expanded disk.

```sh
profile=${PWD##*/}
sha256sum -c SHA256SUMS &&
  zstd -d --sparse "tilo-dev-$profile.img.zst" &&
  sha256sum -c "tilo-dev-$profile.img.sha256"
```

Stop on any error. Writing the expanded disk erases its destination. Use
only a spare external SSD larger than 64 GiB and keep the internal disk
intact. This unsigned, unencrypted system has a shared development account.
Use disposable data on an isolated network. Keep both the archive and
expanded disk private.

For a QCOW2 disk and the container archive, use `board` instead of
`board-usb`. The disk is in `publish/os-board/<profile>/disk/disk.qcow2`.

For a container alone, use [container-only development staging](../../docs/development-signing.md#container-only-development-staging)
with the same `TILO_HARDWARE_PROFILE` set in the rootful build environment.
Use the isolated development origin and signing material described there.
That step stops before disk imaging. There is no production update channel
for these profiles. Before offering installation, test unlock, storage,
networking, audio, power management, updates and recovery on each model.

## Local firmware input

For the Lenovo profile, place these six files and `manifest.json` in
`os/hardware/firmware/lenovo-83ed/`. This directory is a local build input;
firmware blobs must not be committed. Keep the matching pair from one source revision
when selecting `qccdsp8380.mbn` and `cdsp_dtbs.elf`.

- `qcdxkmsuc8380.mbn`
- `qcvss8380.mbn`
- `qcadsp8380.mbn`
- `adsp_dtbs.elf`
- `qccdsp8380.mbn`
- `cdsp_dtbs.elf`

The manifest has exactly three fields: `schema_version` (integer `1`),
`profile` (`"lenovo-83ed"`), and `files` (an object mapping each of the six
basenames to its lowercase SHA-256). Hashes bind the selected local copies;
they do not prove compatibility or establish a publisher's signature.

### Upstream firmware candidate for Lenovo 83ED

[linux-firmware commit f5b443a8](https://kernel.googlesource.com/pub/scm/linux/kernel/git/firmware/linux-firmware.git/+/f5b443a84fcb2728196f7ec0f872ed5d6d416bf0)
added `cdsp_dtbs.elf` and updated `qccdsp8380.mbn` together. That revision has
all six files the profile requests. The [candidate manifest](upstream/lenovo-83ed/manifest.json)
pins the uncompressed upstream bytes for device testing. The board release
still imports the separately pinned OCI artifact in `os/publication.env`.

To check a local linux-firmware Git checkout, set `LINUX_FIRMWARE` to the
checkout path and run this from the Tilo repository root with Bash and jq.
The temporary directory stays separate from the build inputs.

```bash
(
  set -euo pipefail
  revision=f5b443a84fcb2728196f7ec0f872ed5d6d416bf0
  candidate=$(mktemp -d)
  trap 'rm -rf "$candidate"' EXIT
  cp os/hardware/upstream/lenovo-83ed/manifest.json "$candidate/"
  profile=os/hardware/profiles/lenovo-83ed.json
  jq -e --slurpfile profile "$profile" \
    '(.files | keys) == ($profile[0].firmware | keys)' "$candidate/manifest.json" >/dev/null
  jq -r '.firmware[]' "$profile" > "$candidate/paths"
  while read -r path; do
    git -C "${LINUX_FIRMWARE:?}" show "$revision:$path" > "$candidate/${path##*/}"
  done < "$candidate/paths"
  cd "$candidate"
  jq -r '.files | to_entries[] | "\(.value)  \(.key)"' manifest.json | sha256sum -c -
)
```

Review `WHENCE`, `LICENSES/LICENSE.qcom` and `LICENSES/NOTICE.qcom` at that
same revision and carry the applicable notices with the image. Keep any
Windows driver extracts private. Before changing the release pins, test the
whole upstream set with the target kernel on the 83ED, including display,
video, audio and compute DSP startup, suspend and resume. Publish the reviewed
firmware artifact, pin its digest and manifest together and verify the signed
board image and its update path.

## Image build integration

Select the profile when building on native aarch64 Linux, after configuring
the normal pinned build inputs, registry access, generation and owner key:

Set `TILO_TARGET_IMGREF` explicitly to the reviewed update tag or SHA-256 digest
in the signature-required `registry.tilo.so/tilo/tilo` repository. It must identify
a published channel or artifact that retains this board's firmware and device
tree; this guide does not designate a release that has not been published.
Non-generic builds reject a missing reference before building and bind it into
the immutable hardware metadata. The installer uses that reference, permits an
identical override, and rejects a conflicting override before any disk work.
Generic images retain the official `latest` default and trusted overrides.

### CI-built Lenovo install image

The Lenovo board's release is `tools/ci/publish/os-release.sh` (`sign-board` and
`publish-board`, run on a release tag; `os-image.sh board` builds the unsigned dev
board image). Its firmware is the
reviewed OCI artifact `TILO_LENOVO_FIRMWARE_REF` with its independently pinned
`TILO_LENOVO_FIRMWARE_MANIFEST_SHA256` (`os/publication.env`): a native Linux OCI image
containing only `/firmware/`, the manifest and exactly the files named by the selected hardware
definition, packaged with a `FROM scratch` / `COPY` image. The release image's layers that read
the hardware profile are built again with it on a native ARM64 node, with those inert files
imported; it is independently rebuilt, its composefs/UKI seal is closed by installing it to a
disposable disk, its target prediction is signed, and the signed ARM64 image is published at
`code.tilo.so/tilo/tilo:lenovo-83ed-<full-main-commit>` and `lenovo-83ed-gen<N>`, with
`lenovo-83ed-latest` moved to it. The image binds that exact immutable tag as its update
reference; installed boards find their successor through `lenovo-83ed-latest`
(docs/security/board-successor-updates.md). Its SLSA provenance binds the board, its hardware
definition, the firmware artifact and manifest digest. Obtain the final `repo@sha256:...` digest
from the registry tag and verify its Cosign signature and provenance before a physical install.

It does not join the generic multiarch `latest`/`genN` release series. QEMU's `virt` machine
cannot boot the Lenovo device tree its UKI carries, so the release validates the disk install
and the signed image without claiming a physical boot; the generic ARM64 image runs the full VM
desktop check. The first laptop boot and device drivers still require on-device acceptance.

Local driver invocations may instead use `--hardware-profile` with already
staged, verified firmware. Firmware transfer and hash checks establish build
input identity, not hardware functionality or an installable image. A board
image's embedded device tree is not a substitute for a generic VM image.

```sh
TILO_HARDWARE_PROFILE=lenovo-83ed ./os/build.sh
```

The image builder runs `os/dev/prepare-hardware-profile.py` as root after
installing the selected kernel and before dracut builds the initramfs. It
reads the profile's local firmware directory through a build mount. An
explicit profile cannot be combined with `TILO_SKIP_BUILD=1`; the profile
must be included in a newly built image. Set `KERNEL_RPMS_REF` explicitly
when using a separately built native ARM64 kernel artifact.

The preparer validates every input hash and all paths before writing. It
rejects symlink redirects, a missing or malformed DTB, architecture mismatch,
and incomplete manifests. It writes root-owned files with mode `0644`:

- `/usr/lib/firmware/qcom/x1e80100/LENOVO/83ED/` contains the six firmware files.
- `/etc/dracut.conf.d/41-tilo-hardware.conf` includes those exact firmware paths
  plus the profile's reviewed distro-firmware paths in the initramfs, where
  display and input can need them during disk unlock.
- `/usr/lib/tilo/hardware-profile.json` binds the model, aarch64 architecture,
  kernel-specific DTB path, that DTB's SHA-256, and `target_update_ref`. The UKI
  builder validates this immutable image input before embedding the device
  tree and signing.
- `/usr/lib/tilo/hardware-profile-definition.json` holds the reviewed definition
  used to validate that generated profile.

Passing `--profile generic` creates no files and needs no local firmware.
These checks prepare build inputs; a signed image, VM installer checks, and a
live boot on the laptop are still needed to establish bootability. Other
firmware dependencies, including Wi-Fi and Bluetooth, must be checked against
the chosen kernel and image packages.

## Orange Pi 3B

Read the revision printed on the board before choosing a disk. Both use the
RK3566 and the same U-Boot build. Each disk embeds a different Linux device
tree in its unified kernel image. If you cannot confirm the revision, stop
before writing a card.

| Revision | Development profile | Linux device tree | First boot |
| --- | --- | --- | --- |
| [v1.1](https://tilo.so/docs/install/#disk=orangepi-3b-v1-1) | `orangepi-3b-v1-1` | `rockchip/rk3566-orangepi-3b-v1.1.dtb` | Connect Ethernet, a screen and a keyboard for the greeter. |
| [v2.1](https://tilo.so/docs/install/#disk=orangepi-3b-v2-1) | `orangepi-3b-v2-1` | `rockchip/rk3566-orangepi-3b-v2.1.dtb` | Connect Ethernet before power-on. Automatic sign-in waits for time sync. |

Both profiles include the microSD host driver (`dw_mmc-rockchip`) so Linux
can mount the root filesystem, and the Ethernet driver (`dwmac-rk`).
U-Boot has no video driver here. The monitor stays dark until Linux starts
the HDMI driver.

### Orange Pi 3B v2.1

Only the v2.1 profile stages AP6256 firmware and loads `brcmfmac` during
early SDIO enumeration. Wi-Fi on v1.1 is unverified.

Fedora's `linux-firmware` does not ship the AP6256 files `brcmfmac` loads.
`os/dev/fetch-orangepi-wifi-firmware.sh` stages Armbian's published
`brcmfmac43456-sdio.{bin,clm_blob,txt}`, pinned by SHA-256 in
`os/external-assets/board-assets.tsv`, into
`os/hardware/firmware/orangepi-3b-v2-1/` with their manifest; the aarch64 dev
job runs it before building the board image. The SDIO node has no
`brcm,board-type`, so the driver first asks for names carrying the machine's
compatible string, `brcmfmac43456-sdio.xunlong,orangepi-3b-v2.1.*`; the
profile installs both sets. The NVRAM text names Broadcom's sample MAC
`00:90:4c:c5:12:38`; the image installs it without that line, so boards do
not share one address. NetworkManager keeps the permanent MAC for `brcmfmac`
and turns its power saving off
(`os/etc/NetworkManager/conf.d/10-tilo-brcmfmac.conf`): the driver drops the
link when the address is changed, and while scanning with power saving on.
The onboard Ethernet PHY drops the cable after idle while Energy Efficient
Ethernet is on, so a NetworkManager
dispatcher (`os/usr/lib/NetworkManager/dispatcher.d/10-tilo-disable-eee`)
turns EEE off whenever `end0` comes up.

The profile is `"always_on": true`. `os/dev/install-board-layer.sh` gives such
a board image a session instead of a greeter:
`tilo-board-headless-session@<account>.service`, enabled by the disk step for
the account it creates, runs the person's Tilo session headless (the image's
`tilo-account-session@<account>.service`, a PAM login through greetd's stack),
and on the display while a sink is connected (`tilo-seat-session`). greetd and sleep are
masked, chrony accepts the first NTS certificate before the clock can be
checked against it (the board has no battery-backed clock), and
`tilo-boot-health` judges the boot by that session.

The board's debug UART is `ttyS2` at 1500000 baud (the device tree's
`stdout-path`). The image's generic `console=` arguments override that
path, so the profile names it in `kernel_args` as `console=ttyS2,1500000n8`,
with `earlycon` so output starts before the UART driver binds.

### Prepare an Orange Pi 3B development card

Use a spare microSD card of at least 32 GB. Keep your working card for
recovery. **Writing the disk image erases the entire destination card.**

[Download a development disk](#download-a-development-disk) or
[build an SD image](#development-sd-images) with `board` set to the exact
profile from the table. This is an unsigned development disk. The
development image signer covers the container image separately. The SD
disk has no release signature or physical boot qualification.

Before a full build, `t test os-orangepi-boot` checks the loader layout and
SD export on a disposable disk. The real board build uses
`os/dev/build-orangepi-uboot.sh` to build U-Boot and Trusted Firmware-A
from pinned sources. The export includes both source archives and
`pins.sha256`, which records their digests and the digest of the Rockchip
DDR initialization blob. The export includes its license in `LICENSE.rkbin`.

The mask ROM reads `idbloader.img` at sector 64. U-Boot’s second stage
(`u-boot.itb`) starts at sector 16384 inside the 15 MiB partition labelled
`rockchip-loader`. The EFI system partition begins at sector 32768.
`os/dev/install-rockchip-loader.py` checks the reserved space before
writing. After conversion to raw format, the exporter compares both boot
stages byte for byte and checks the ARM64 fallback loader on the EFI partition.

For first boot, connect the debug UART before power-on. A blank monitor
during U-Boot is expected. Verify HDMI, keyboard input, Ethernet and
recovery with the original card. On v2.1 also verify Wi-Fi. Before using this disk for ongoing
work, qualify cold boot and an authenticated update and rollback on the
board, checking that the hardware profile, identity and data survive.

## Hardkernel ODROID-M1S

Check the board marking before writing a card. ODROID-M1 and ODROID-M2
need different boot files. Follow the [ODROID-M1S guide](https://tilo.so/docs/install/#disk=odroid-m1s)
and use a spare microSD card of at least 32 GB. Power off, insert the
card, connect HDMI and a USB keyboard, then power on. If your usual
system starts, power off and check the card and boot source. Leave
the built-in eMMC intact.

The development profile `odroid-m1s` pairs the RK3566 kernel tree
`rockchip/rk3566-odroid-m1s.dtb` with `odroid-m1s-rk3566_defconfig`.
Once the card's SPL runs, it loads U-Boot from microSD. Tilo's U-Boot
uses a temporary environment and scans only that card. These settings
cannot control which loader the board starts first. Physical boot,
display, networking and recovery still need testing.

## PINE64 Quartz64

Read the model letter on the board. Both models use the RK3566, but the
bootloader and Linux device tree differ. If the marking is hard to read,
compare the connectors with the photos from PINE64.

| Board | How to tell them apart | Profile | Kernel tree under `rockchip/` |
| --- | --- | --- | --- |
| [Model A](https://pine64.org/devices/quartz64_model_a/) | Full-size PCIe slot | `quartz64-a` | `rk3566-quartz64-a.dtb` |
| [Model B](https://pine64.org/devices/quartz64_model_b/) | M.2 slot | `quartz64-b` | `rk3566-quartz64-b.dtb` |

Use the [Model A guide](https://tilo.so/docs/install/#disk=quartz64-a)
or the [Model B guide](https://tilo.so/docs/install/#disk=quartz64-b).
Write the development disk to a spare microSD card of at least 32 GB.
Keep the original boot media for recovery. If another system starts,
check the board and boot source before trying again. Leave eMMC and
SPI flash intact.

Physical boot and recovery are unverified. Test HDMI, a USB keyboard and
wired Ethernet first. For serial diagnostics use UART2 at 1500000 8N1.
Check a cold start and recovery with the original media before relying on
the board.

## SOQuartz and Radxa CM3

Read the markings on both boards. The small module holds the processor.
The larger carrier has the ports and microSD slot. The two combinations
below use the same RK3566 chip but require different boot files.

| Module | Carrier | Development disk | Kernel tree under `rockchip/` |
| --- | --- | --- | --- |
| PINE64 SOQuartz | Raspberry Pi Compute Module 4 IO Board | [`soquartz-cm4`](https://tilo.so/docs/install/#disk=soquartz-cm4) | `rk3566-soquartz-cm4.dtb` |
| Radxa CM3 | Radxa CM3 IO | [`radxa-cm3-io`](https://tilo.so/docs/install/#disk=radxa-cm3-io) | `rk3566-radxa-cm3-io.dtb` |

If you have a SOQuartz Blade or Model A carrier, a Raspberry Pi module,
or a Radxa CM3S, stop here. Choose the exact combination before writing
a card. See the [SOQuartz carrier notes](https://wiki.pine64.org/wiki/SOQuartz_Software_Releases)
and [Radxa CM3 kit guide](https://docs.radxa.com/en/som/cm/cm3/other-os/android/install-os)
for help identifying the hardware.

[Write the matching disk](#download-a-development-disk) to a spare
microSD card of at least 32 GB. With power disconnected, insert it in
the carrier and connect HDMI and a USB keyboard. Keep the original card
and leave eMMC intact. If the usual system starts or the screen stays
blank, power off, remove the test card and restore your original boot
media. Check the module and carrier again before trying another boot.

These images are for development. Physical boot, display, input, networking
and recovery still need testing on each combination.

## Radxa ROCK 3C, ZERO 3E and ZERO 3W

Check the printed model before downloading. All three use an RK3566.
Each needs its own Linux device tree. These are development disks.
Physical boot, display, networking and recovery remain unverified.

| Printed model | Profile | Kernel tree under `rockchip/` |
| --- | --- | --- |
| [ROCK 3C](https://tilo.so/docs/install/#disk=rock-3c) | `rock-3c` | `rk3566-rock-3c.dtb` |
| [ZERO 3E](https://tilo.so/docs/install/#disk=radxa-zero-3e) | `radxa-zero-3e` | `rk3566-radxa-zero-3e.dtb` |
| [ZERO 3W](https://tilo.so/docs/install/#disk=radxa-zero-3w) | `radxa-zero-3w` | `rk3566-radxa-zero-3w.dtb` |

- [ROCK 3C](https://docs.radxa.com/en/rock3/rock3c) has a separate loader.
  Stop if the board says ROCK 3A or 3B.
- On the [ZERO 3](https://docs.radxa.com/en/zero/zero3), the 3E has an
  Ethernet jack and the 3W does not. Connect the keyboard to the USB host
  port. The two boards share a [loader that reads a hardware ID](https://github.com/u-boot/u-boot/blob/v2026.07/board/radxa/zero3-rk3566/zero3-rk3566.c).
  This identifies the board for U-Boot. It cannot change the Linux tree
  already embedded in the image.

[Download the matching disk](#download-a-development-disk) and write it
to a spare microSD card of at least 32 GB. Keep the original card for
recovery. Power off before swapping cards. If the board starts its existing
system instead, stop and check the boot order. Leave eMMC intact.
For the first boot, test HDMI and USB input before relying on networking.
On the 3W, plan for offline setup.

## Rockchip RK3588 family

Read the model printed on the board before downloading a disk. If the
suffix differs, stop. For example, the ROCK 5B+ needs different boot
files from the ROCK 5B. These development images have no physical boot
qualification or production update channel.

| Printed model | Profile | Processor | Kernel device tree |
| --- | --- | --- | --- |
| [Orange Pi 5](https://tilo.so/docs/install/#disk=orangepi-5) | `orangepi-5` | RK3588S | `rk3588s-orangepi-5.dtb` |
| [Orange Pi 5B](https://tilo.so/docs/install/#disk=orangepi-5b) | `orangepi-5b` | RK3588S | `rk3588s-orangepi-5b.dtb` |
| [Orange Pi 5 Plus](https://tilo.so/docs/install/#disk=orangepi-5-plus) | `orangepi-5-plus` | RK3588 | `rk3588-orangepi-5-plus.dtb` |
| [Orange Pi 5 Max](https://tilo.so/docs/install/#disk=orangepi-5-max) | `orangepi-5-max` | RK3588 | `rk3588-orangepi-5-max.dtb` |
| [Orange Pi 5 Ultra](https://tilo.so/docs/install/#disk=orangepi-5-ultra) | `orangepi-5-ultra` | RK3588 | `rk3588-orangepi-5-ultra.dtb` |
| [FriendlyELEC NanoPi R6C](https://tilo.so/docs/install/#disk=nanopi-r6c) | `nanopi-r6c` | RK3588S | `rk3588s-nanopi-r6c.dtb` |
| [FriendlyELEC NanoPi R6S](https://tilo.so/docs/install/#disk=nanopi-r6s) | `nanopi-r6s` | RK3588S | `rk3588s-nanopi-r6s.dtb` |
| [FriendlyELEC NanoPC-T6](https://tilo.so/docs/install/#disk=nanopc-t6) | `nanopc-t6` | RK3588 | `rk3588-nanopc-t6.dtb` |
| [FriendlyELEC NanoPC-T6 LTS](https://tilo.so/docs/install/#disk=nanopc-t6-lts) | `nanopc-t6-lts` | RK3588 | `rk3588-nanopc-t6-lts.dtb` |
| [Hardkernel ODROID-M2](https://tilo.so/docs/install/#disk=odroid-m2) | `odroid-m2` | RK3588S2 | `rk3588s-odroid-m2.dtb` |
| [ArmSoM Sige7](https://tilo.so/docs/install/#disk=armsom-sige7) | `armsom-sige7` | RK3588 | `rk3588-armsom-sige7.dtb` |
| [Radxa ROCK 5A](https://tilo.so/docs/install/#disk=rock-5a) | `rock-5a` | RK3588S | `rk3588s-rock-5a.dtb` |
| [Radxa ROCK 5B](https://tilo.so/docs/install/#disk=rock-5b) | `rock-5b` | RK3588 | `rk3588-rock-5b.dtb` |
| [Radxa ROCK 5B+](https://tilo.so/docs/install/#disk=rock-5b-plus) | `rock-5b-plus` | RK3588 | `rk3588-rock-5b-plus.dtb` |
| [Radxa ROCK 5T](https://tilo.so/docs/install/#disk=rock-5t) | `rock-5t` | RK3588 | `rk3588-rock-5t.dtb` |
| [Radxa ROCK 5C](https://tilo.so/docs/install/#disk=rock-5c) | `rock-5c` | RK3588S2 | `rk3588s-rock-5c.dtb` |
| [Radxa ROCK 5 ITX](https://tilo.so/docs/install/#disk=rock-5-itx) | `rock-5-itx` | RK3588 | `rk3588-rock-5-itx.dtb` |
| [FriendlyELEC CM3588 NAS](https://tilo.so/docs/install/#disk=cm3588-nas) | `cm3588-nas` | RK3588 | `rk3588-friendlyelec-cm3588-nas.dtb` |
| [Cool Pi 4B](https://tilo.so/docs/install/#disk=coolpi-4b) | `coolpi-4b` | RK3588S | `rk3588s-coolpi-4b.dtb` |
| [Indiedroid Nova](https://tilo.so/docs/install/#disk=indiedroid-nova) | `indiedroid-nova` | RK3588S | `rk3588s-indiedroid-nova.dtb` |

For the [CM3588 NAS kit](https://wiki.friendlyelec.com/wiki/index.php/CM3588),
check the carrier board as well as the module. Use an HDMI output and leave
the NAS drives disconnected while testing the spare card. A different CM3588
carrier needs its own device tree.

The [Cool Pi 4B](https://forum.cool-pi.com/topic/130/coolpi-4b-product-spec-introduction)
and [Indiedroid Nova](https://wiki.indiedroid.us/en/Nova/user-guide) have
different RK3588S trees and loaders. Select the exact board, use microSD
and connect a micro-HDMI display. Keep a USB keyboard handy. Wireless,
Ethernet and eMMC boot are unverified on both boards.

The [NanoPi R6C](https://wiki.friendlyelec.com/wiki/index.php/NanoPi_R6C)
has two Ethernet ports. The [R6S](https://wiki.friendlyelec.com/wiki/index.php/NanoPi_R6S)
has three. Check the printed model as well. Test each Ethernet port separately
and leave the board disconnected from your primary network during setup.

For the [NanoPC-T6](https://wiki.friendlyelec.com/wiki/index.php/NanoPC-T6),
check for **LTS** on the board. Both disks use the same
[U-Boot hardware ID check](https://github.com/u-boot/u-boot/blob/v2026.07/board/friendlyelec/nanopc-t6-rk3588/nanopc-t6-rk3588.c).
Each disk still carries a different Linux device tree. Use an HDMI output,
not the HDMI input.

On the [ODROID-M2](https://www.hardkernel.com/shop/odroid-m2-with-4gbyte-ram/),
note the boot priority switch position before changing it. With power off,
select microSD. Restore the switch position after testing. On the
[ArmSoM Sige7](https://docs.armsom.org/armsom-sige7), use the TF slot and
leave eMMC intact. Neither disk is an eMMC installer.

The [ROCK 5B and 5B+](https://docs.radxa.com/en/rock5/rock5b/getting-started/introduction)
and the standard [ROCK 5T](https://docs.radxa.com/en/rock5/rock5t/getting-started/introduction)
use one U-Boot build. It checks the memory type and board ID to select
a boot configuration. Linux has a separate tree in each disk’s kernel
image. Use the exact printed model, even when testing a second board
with the same amount of RAM. The 5T Industrial uses the RK3588J.
If you see **Industrial** or **RK3588J**, stop. The standard 5T disk
is for the RK3588. Leave onboard storage intact and test from microSD.

The [ROCK 5A](https://dl.radxa.com/rock5/5a/docs/radxa_rock5a_product_brief.pdf#page=5)
and [ROCK 5C](https://docs.radxa.com/en/rock5/rock5c/getting-started/introduction)
use different bootloaders even though both kernel filenames start with
`rk3588s`. Check the board and processor markings. The **5C Lite** uses an
RK3582 and is outside this set. For the [ROCK 5 ITX](https://docs.radxa.com/en/rock5/rock5itx/hardware-design/hardware-interface),
use the microSD slot and HDMI output. Leave SATA drives disconnected during
the first boot and recovery test.

The [5 Max](https://github.com/torvalds/linux/blob/master/arch/arm64/boot/dts/rockchip/rk3588-orangepi-5-max.dts)
and [5 Ultra](https://github.com/torvalds/linux/blob/master/arch/arm64/boot/dts/rockchip/rk3588-orangepi-5-ultra.dts)
share an RK3588 but route displays differently. Use an HDMI **output** for
the first boot. The Max tree enables two HDMI outputs. The Ultra tree
enables HDMI1 only. Test both Max outputs separately. Use wired Ethernet
during setup on either model. Wireless and Bluetooth are unverified.

For an **Orange Pi 5B**, look for the B on the board. Build with
`t test os-board-sd-orangepi-5b` and use a spare microSD card. The
[5B device tree](https://github.com/torvalds/linux/blob/master/arch/arm64/boot/dts/rockchip/rk3588s-orangepi-5b.dts)
assigns `mmc0` to onboard eMMC and `mmc1` to microSD. The 5B loader
looks for Tilo on microSD. If the board starts the system on eMMC,
stop and check the boot order. Keep eMMC intact for recovery.
The exported checksums cover the U-Boot sources and
`orangepi-5b-uboot.sh`, which prepares the 5B configuration.

1. Follow the [development SD image instructions](#development-sd-images)
   with the matching profile. Keep your working card for recovery.
2. With power off, connect HDMI, a USB keyboard and wired Ethernet.
   If you have a debug UART, capture the log from power-on at 1,500,000 baud.
3. Boot from the spare card. Check the reported model and kernel profile,
   then verify display, input and networking. If the board keeps starting
   its existing system, check its boot order before changing anything.
   Keep the onboard firmware intact.
4. Power off, put the original card back and confirm recovery. Record
   the board revision and RAM size alongside the boot results.

For a quick loader build, run `t test os-rockchip-loader-rock-5b`
for all three models in the 5B family. This compiles Trusted Firmware-A
and U-Boot on ARM64 and reads the boot configurations from the resulting
image without waiting for the desktop build. Use `t test os-orangepi-boot`
to check disk layout and rejection of mismatched images and loaders.

Before installing the loader, Tilo checks the image profile and U-Boot’s
default FIT board identifier. The shared loaders must contain all three Radxa
identifiers or both NanoPC-T6 identifiers. SD export verifies the configuration
and reads back both stages from the finished disk.

## Lenovo wireless verification

The locally inspected 7.2.5 kernel's Lenovo DTB declares Wi-Fi `pci17cb,1107`
and Bluetooth `qcom,wcn7850-bt`; these match the inspected Windows Wi-Fi PCI
identity (`17cb:1107`, subsystem `17aa:e0e9`) and FastConnect 7800 UART device.
Its config enables ath12k, QCA UART Bluetooth, and XZ-compressed firmware loading.
The inspected diagnostic runtime contains `atheros-firmware-20260622-1.fc44`,
including WCN7850 Wi-Fi firmware and `qca/hmtbtfw20.tlv`, `hmtnv20.bin`,
`hmtnv20.b10f`, and `hmtnv20.b112` (stored compressed). This is evidence about
local inputs, not a completed or signed final OS image.

For this Bluetooth compatible, the kernel selects `hmtbtfw<ROM>.tlv` and
`hmtnv<ROM>.b<board>` from controller responses; `hpbtfw21`/`hpnv21` files do
not establish WCN7850 support. Record the actual ROM/board ID and firmware
requests during a live boot before selecting any additional NVM. Likewise,
ath12k board-data selection uses QMI chip/board IDs and an optional variant,
so matching Windows PCI IDs alone do not prove the selected board entry.

The OS explicitly installs `NetworkManager-wifi` and `wireless-regdb` from
the frozen RPM snapshot. Regenerate that snapshot after this package-set
change; the build preflight rejects the previous manifest. Inspect the final
image for the firmware, Wi-Fi plugin, and signed regulatory database, then
verify Wi-Fi association, Bluetooth initialization/pairing, and suspend/resume
on the laptop. The diagnostic runtime and QEMU tests cannot establish those
physical-device results.

### Wi-Fi before the root is open

Sibling unlock (docs/device-reach.md) can join the owner's unlock Wi-Fi
networks from the initramfs, so the profile carries the radio there. Its
`system_firmware` adds the WCN7850's `ath12k/WCN7850/hw2.0/amss.bin`,
`m3.bin` and `board-2.bin`, and the signed `regulatory.db` and
`regulatory.db.p7s` cfg80211 loads. `board-2.bin` is one container for every
WCN7850 board; it holds the entry ath12k builds for the Yoga's subsystem,
`bus=pci,vendor=17cb,device=1107,subsystem-vendor=17aa,subsystem-device=e0e9,qmi-chip-id=2,qmi-board-id=255`
(the device tree names no calibration variant), and the regulatory data it
also reads. The `ncm865` firmware beside it is for another module and stays out.

`boot_modules` names the drivers udev would otherwise find only after
switch-root: `ath12k` and its PCI front end `ath12k_wifi7`, `mac80211`,
`cfg80211`, the MHI bus and QRTR-over-MHI transport ath12k talks QMI over
(`mhi`, `qrtr`, `qrtr-mhi`, `qmi_helpers`), the WCN7850 power sequencer
(`pwrseq-qcom-wcn`), the PCI power-control driver that asks it to power the
radio before the bus is scanned (`pci-pwrctrl-pwrseq`), and the PCIe PHY
(`phy-qcom-qmp-pcie`). The PCIe controller driver (`CONFIG_PCIE_QCOM`) and
the power-sequencing and PCI power-control cores are built in. Generic images
carry none of this.

`os/scripts/verify-board-initramfs.py` runs after dracut in every board
build and reads the result back with `lsinitrd`: each profile firmware file
and modular boot driver must be there, and when the sibling unlock's network is,
NetworkManager's Wi-Fi plugin, `wpa_supplicant` and its D-Bus activation file
too. That proves the pieces are present. Only the laptop can show that the
radio powers up, picks that board entry and associates before the root opens.

### Lenovo 83ED Wi-Fi wake policy

The optional version-2 `wifi_wake_on_wlan` field currently admits only numeric
`0` on the exact Lenovo 83ED/aarch64/Yoga Slim 7x definition. The production
profile preparer installs a NetworkManager connection default matching
`driver:ath12k_wifi7_pci` into the selected board image. Generic images and
other boards receive no such policy. No Wi-Fi power-save, autoconnect,
credentials, or unrelated connection settings are changed.

This prevents fresh/default WCN7850 profiles from enabling WoWLAN. It addresses
an observed retained-firmware deep-resume failure (MHI resume followed by
`ESHUTDOWN`), not a proven kernel repair. Physical non-WoW deep resume must
still be tested on the laptop before claiming reconnection is fixed.

As specified by [NetworkManager connection defaults](https://networkmanager.pages.freedesktop.org/NetworkManager/NetworkManager/NetworkManager.conf.html),
an existing explicit `802-11-wireless.wake-on-wlan=0x8` (magic packet) wins over
the generated default. The source did not create that explicit setting; do not
rewrite every saved profile or disable functional wake on unrelated hardware.
For an owner-approved diagnostic correction on this affected device, first
identify its exact active NetworkManager UUID and read only that profile's wake
field plus `iw phy <exact-phy> wowlan show`. Use numeric `0` with
`nmcli connection modify uuid <exact-uuid> 802-11-wireless.wake-on-wlan 0`;
`none` is not accepted by the installed nmcli. Then `iw phy <exact-phy> wowlan
disable` clears the already-applied kernel trigger. Verify both readbacks before
a controlled resume test. These commands require normal device-owner authority;
the generated default neither executes them nor silently migrates explicit
settings. A NetworkManager restart alone cannot repair an already failed MHI
transport.

### Lenovo 83ED keyboard and disable-while-typing

libinput enables a touchpad's disable-while-typing only against a keyboard it
tags internal, and its shipped quirks tag only PS/2 keyboards that way. The
83ED's built-in keyboard is I2C HID (`hid-over-i2c 048D:8987`, bus `0x18`), so
without help libinput never pairs it with the `0488:1054` touchpad and the
Settings toggle has nothing to switch on.

Each `internal_keyboards` entry names the keyboard's bus (`i2c` or `spi`),
uppercase vendor and product ids, exact evdev name and the board's first
device-tree `compatible` string. The preparer writes them, ANDed, into
`/usr/share/libinput/50-tilo-<profile>.quirks` as
`AttrKeyboardIntegration=internal`. Values are literal: no glob characters,
so the section can match only that keyboard on that board. On a board with a
device tree the entry carries that board's `compatible`; on a
firmware-described board it carries `"devicetree_compatible": null` and the
section matches the definition's `dmi` identity instead, through
`MatchDMIModalias=dmi:<sys_vendor>:<product_name>:`. Something must confine
the quirk either way, so an entry on a board with neither is refused.
`/etc/libinput/local-overrides.quirks` stays the administrator's.

On the laptop, `libinput quirks list /dev/input/event<N>` (libinput-utils)
names the attribute for the keyboard node; with stock quirks alone it
prints nothing.

## Handheld PCs

A handheld PC is a firmware-described x86-64 board: it has no device tree,
its panel is mounted in portrait, and its built-in controls are not a
laptop's. Six profiles describe the boards this image targets —
`steamdeck-jupiter` (Steam Deck LCD, Aerith), `steamdeck-galileo` (Steam Deck
OLED, Sephiroth), `rog-ally-rc71l`, `rog-ally-x-rc72l`, `legion-go-8apu1` and
`legion-go-s-8aps1`. Each carries `"devicetree": null`, the DMI identity the
firmware reports, and the panel orientation below.

These are the board's *firmware* description, not a device tree: the kernel's
ACPI tables describe the same devices, so nothing here needs a DTB and the
UKI embeds none. A profile on these boards is what names the model to
model-bound settings — the panel orientation and, for a keyboard whose
`internal_keyboards` entry carries `"devicetree_compatible": null`, the
libinput quirk that pairs it with the touchpad.

### The panel is mounted in portrait

The built-in panel is a portrait panel turned on its side. The kernel has to
be told, because it is the kernel that draws the first console frame and
sets up the scanout before the compositor runs: without it, the splash and
the disk-unlock prompt are drawn sideways and the modesetting driver
advertises the wrong orientation to the compositor, which then turns the
picture a second time. The profile names the connector in `kernel_args`:

```json
"kernel_args": ["video=eDP-1:panel_orientation=right_side_up"]
```

The connector is `eDP-1` because it is the built-in panel, and the value is
the orientation the panel is physically mounted at (its own long edge along
the machine's left). This rides the same sealed-command-line path as every
other profile argument, so it is measured into PCR 11 rather than patched in
at runtime.

The compositor takes the kernel's orientation at face value — a native-portrait
panel therefore needs no second rotation and no copy pass. It only turns the
panel further when the accelerometer reports the device was rotated
(`crates/desktop/session/src/rotation.rs`), and that path already refuses to
touch an external monitor.

### Controls

The built-in keyboard and touchscreen are ordinary evdev devices and follow
the same path as a laptop's: libinput, then the compositor, then the focused
surface, with the on-screen keyboard driven by text focus rather than by any
handheld-specific code. The DMI-bound quirk above is what makes the built-in
keyboard pair with the touchpad for disable-while-typing.

The face and shoulder buttons and the sticks are a different matter. A
physical controller reaches a focused application over the personal-device
fabric, for play, not for moving focus around the desktop or dismissing a
dialog. Driving Tilo's own UI from an XI2 gamepad is **not implemented**, and
neither is a handheld-specific power or suspend policy (TDP limits and battery
charge thresholds are firmware- and vendor-specific). Those need a design
decision about which chords the shell owns, so this change does not invent
one.

### Verifying one of these boards

`configure`-time checking is not booting. Before claiming a handheld works,
build its profile image on an x86-64 builder with matching kernel, install
it, and on the device check that the panel is upright from the firmware
handle-off, that the greeter accepts the touchscreen and the built-in
keyboard, and that the on-screen keyboard appears when a text field takes
focus. A board whose DMI strings differ from those in its profile silently
gets none of its model-bound settings, so read `/sys/class/dmi/id/product_name`
on the machine and correct the definition rather than widening it.

## Handsets

A handset is the other kind of reduced personal computer: it has a device tree
rather than firmware-described devices, it is panel-first (there is no external
monitor), and it is a personal computer rather than a host, so it suspends.
`pinephone-pro` describes the PinePhone Pro (Rockchip RK3399S); its kernel must
supply `dtb/rockchip/rk3399-pinephone-pro.dtb`.

The profile is data only. The shared aarch64 kernel already builds in the MMC
host, the display controller (`rockchipdrm`, `dw-mipi-dsi`, `analogix-dp`), the
panel backlight and the I2C-HID keyboard path this board needs; the profile's
`boot_modules` names the drivers dracut has to reach before the encrypted root
is open, and the parts of the audio card and camera the kernel has not built in
are what `hardening_defaults` is for.

Both a camera and a microphone are inside this board's one audio/camera card,
and both are kernel options (`CONFIG_MEDIA_SUPPORT`, `CONFIG_SND`) that the
shared image builds in for other boards. So instead of every release step
carrying a list of handset names, the definition says which hardening actions
`tilo harden` may accept by default here and which option each of those relaxes:

```json
"hardening_defaults": [
  {"action": "camera", "driver": "CONFIG_MEDIA_SUPPORT"},
  {"action": "microphone", "driver": "CONFIG_SND"}
]
```

`hardware_profile.py` refuses an action it does not know, a driver that is not
a kernel option, a driver its action does not cover (so a board cannot relax the
camera hardening because of a sound card), and the same action twice. The
declaration is data, not a branch: nothing in the image builder names a board
here.

### What a handset image cannot prove

Everything above is checked at build time, and a correct profile is not a boot.
Installing on the phone itself needs a boot chain the image does not own:
PinePhone Pro wakes its mask ROM with a U-Boot built for that board and written
to the SD card (or the eMMC) in front of the ESP — the Orange Pi's
`idbloader`/`u-boot.itb` path above is the same idea for a different SoC and is
not reusable here. Until such a second-stage loader is built and sealed by the
same release step, the profile is declarative: it describes the board, it does
not make this image flashable onto one.

What a device run has to establish, once a loader exists: the panel upright from
the firmware handle-off, the greeter accepting the touchscreen, the on-screen
keyboard appearing for a text field, suspend and resume from the power button,
and the modem and audio paths (which need `pd-mapper`, `rmtfs`,
`ModemManager` and `callaudiod`, none of which the image installs today).

## Raspberry Pi 4B, 400, Compute Module 4 and Pi 5

Choose the exact model for a development SD disk. The firmware loads a tree
from the EFI system partition for U-Boot. Linux uses the separate device tree
embedded in the unified kernel image (UKI).

| Model | Hardware profile | Kernel tree under `broadcom/` |
| --- | --- | --- |
| [Raspberry Pi 4 Model B](https://tilo.so/docs/install/#disk=raspberry-pi-4b) | `raspberry-pi-4b` | `bcm2711-rpi-4-b.dtb` |
| [Raspberry Pi 400](https://tilo.so/docs/install/#disk=raspberry-pi-400) | `raspberry-pi-400` | `bcm2711-rpi-400.dtb` |
| [Compute Module 4 Lite on the official IO Board](https://tilo.so/docs/install/#disk=raspberry-pi-cm4-io) | `raspberry-pi-cm4-io` | `bcm2711-rpi-cm4-io.dtb` |
| [Raspberry Pi 5 Model B, original BCM2712](https://tilo.so/docs/install/#disk=raspberry-pi-5) | `raspberry-pi-5` | `bcm2712-rpi-5-b.dtb` |
| [Raspberry Pi 5 Model B, BCM2712 D0](https://tilo.so/docs/install/#disk=raspberry-pi-5-d0) | `raspberry-pi-5-d0` | `bcm2712-d-rpi-5-b.dtb` |
| [Raspberry Pi 500](https://tilo.so/docs/install/#disk=raspberry-pi-500) | `raspberry-pi-500` | `bcm2712-rpi-500.dtb` |

The 4B, 400 and CM4 share a BCM2711 and use the same
[U-Boot build](https://docs.u-boot.org/en/latest/board/broadcom/raspberrypi.html).
The [400 device tree](https://github.com/torvalds/linux/blob/master/arch/arm/boot/dts/broadcom/bcm2711-rpi-400.dts)
describes its own power controls. On a physical 400, check shutdown and
power-on, keyboard input at disk unlock, Wi-Fi and recovery from a spare
card before relying on the image. Physical qualification is outstanding.

The CM4 development disk targets the [Lite module on Raspberry Pi’s IO Board](https://www.raspberrypi.com/documentation/computers/compute-module.html)
with at least 4 GiB of RAM and a spare microSD card. The boot partition carries
`bcm2711-rpi-cm4.dtb` for the firmware. The kernel uses the IO Board tree
listed above, which selects USB host mode. The initramfs includes `dwc2` for
early USB input. Verify keyboard input at unlock, HDMI, Ethernet and SD
recovery on the board before relying on it.
The eMMC variants and other carrier boards remain unqualified.

On a Pi 5, check the processor marking before choosing an image. Look for
**D0** at the end of the marking as shown in [Raspberry Pi’s identification
guide](https://pip-assets.raspberrypi.com/categories/1129-pcn/documents/RP-006041-PC-2-PCN%20Raspberry%20Pi%205B%20Rev%204.pdf#page=5).
If the marking is hidden, confirm the stepping with the supplier. RAM size
alone does not identify it.

Both Pi 5 trees include RP1. The [D0 kernel tree](https://github.com/torvalds/linux/blob/master/arch/arm64/boot/dts/broadcom/bcm2712-d-rpi-5-b.dts)
changes the GPIO layout and pin controller. Each SD disk carries only the
matching firmware tree alongside its board-specific UKI. On each stepping
verify cold boot, SD access, USB keyboard, HDMI, networking and recovery from
a second card before relying on the disk. Neither profile covers Pi 500 or CM5.

For a **Pi 500**, use the dedicated development image on a spare microSD card.
The firmware loads Raspberry Pi’s `bcm2712-rpi-500.dtb`. Linux uses its
own D0 tree with the [Pi 500 changes](https://github.com/raspberrypi/linux/blob/ba32401d1a428be5a16e4900d03ec8334f8e5a42/arch/arm64/boot/dts/broadcom/bcm2712-rpi-500.dts)
for board identity, power key debounce and GPIO names. Physical qualification
is outstanding. Test the built-in keyboard at unlock and shutdown and restart
with the power key in addition to the Pi 5 checks above.

The hardware profile names kernel objects. For example, the Pi 5 RP1
controller is `rp1_pci` in the kernel's module inventory. The corresponding
kernel configuration symbol is `CONFIG_MISC_RP1`. Check the files in the
pinned kernel under `/usr/lib/modules/<version>/` when changing a profile.
The config fragment in the source tree describes the next kernel build.

The pinned ARM64 7.2.10 image has PCIe and NVMe built in. It ships
`sdhci-iproc`, `rp1_pci`, `pinctrl-rp1` and `clk-rp1` as modules. The
board image builder checks each requested driver against `modules.builtin`
and the installed module files, then includes the modular ones in the
board's initramfs. A missing driver stops the build. This also checks
the display and wireless drivers, including `vc4`, `v3d`, `brcmfmac` and
`cfg80211`.

`v3d` is the render node Mesa's V3DV Vulkan driver talks to. The profile
declares it, but whether its compute shaders run against this board's
workgroup limits and buffer bindings is a device fact — `tilo-ui`'s Vello
compute suite has to be run on a Pi 4 and a Pi 5 to establish it, and the
profile alone proves nothing about it.

Fedora's `brcmfmac-firmware` already ships the BCM43455 files this radio wants,
including the per-board NVRAM for `raspberrypi,4-model-b`,
`raspberrypi,5-model-b` and `500`, so the profiles carry no local firmware and
`system_firmware` stays empty. Boards under 4 GiB are out of scope: the desktop
session does not fit, and the profile is written for the models that hold a
session.

The crash record is honest about what a Pi leaves behind. Its device tree
reserves no memory for `ramoops`, so `storage` is `none`. The PM block's
watchdog is a real one and its driver is a module, so `watchdog` is `module`
with `bcm2835_wdt` in `boot_modules` and `systemd.watchdog_sec=30` on the
command line to feed it; `lockup` is `none` because nothing on that command
line makes a stuck CPU panic.

### Development SD images

Choose the exact profile from the Raspberry Pi table above, the
[Orange Pi 3B table](#orange-pi-3b), the
[Quartz64 table](#pine64-quartz64), the
[Radxa RK3566 table](#radxa-rock-3c-zero-3e-and-zero-3w) or the
[RK3588 table](#rockchip-rk3588-family).
Use a spare card of at least
32 GB for the 16 GiB disk. **Writing the image erases the card.** This is a
development system that runs from the card. It has no production update channel.

Set `board` to your profile. This example uses a Raspberry Pi 400.
`t outputs` starts the build for this checkout and downloads the result.
If you already ran the check, add `--run RUN_ID` to download that exact build.

```sh
board=raspberry-pi-400
t outputs "os-board-sd-$board" --to ./pi-build
cd "pi-build/target/publish/os-board-sd/$board"
sha256sum --check SHA256SUMS
zstd -d --sparse "tilo-dev-$board.img.zst"
sha256sum --check "tilo-dev-$board.img.sha256"
```

Stop if either check fails. In your disk image writer, choose the resulting
`.img` file and confirm the model and capacity of the spare card before
writing. Keep the original boot media available for recovery.

The export comes from the QCOW2 disk built by `os-board-<profile>`.
Before compression the exporter follows the boot entry on the card. It
checks the selected UKI against the deployment digest and compares its
Linux device tree byte for byte with the tree for this profile in the
matching kernel layer. This catches a wrong board revision even when
two boards use the same loader. It then checks that decompressing the
image reproduces the raw disk. The checksums detect damage. They do
not establish who produced the disk.

### Raspberry Pi boot files

For Raspberry Pi, the exporter reads the EFI partition on the converted
disk to verify the firmware, U-Boot, configuration and ARM64 loader.
It also checks the tree supplied to U-Boot separately from the Linux
tree. On the CM4 these have different filenames. The directory includes
the source revision, OS image digest, firmware licence, U-Boot licence
and matching Fedora U-Boot source RPM.

For a quick packaging check across all five profiles, run
`t test os-raspberry-pi-boot`. It uses an ARM64 EFI test application on
disposable GPT disks, checks the full conversion and rejects mismatched
boards and damaged firmware. It does not boot a Pi.

On an ARM64 builder, set `TILO_HARDWARE_PROFILE` to the profile from the
table when running `./os/build.sh`. Set `TILO_DISK_RAW=1` to keep the raw disk. The host needs
`rpm2archive` and GNU tar. The shared asset cache holds the pinned
[Raspberry Pi firmware](https://github.com/raspberrypi/firmware/tree/12eeaa12865869b07db760f4bbb7507ec6f1976c/boot)
and Fedora 44's `uboot-images-armv8` RPM.

The disk step adds `config.txt`, the board's firmware device trees and
Fedora's `rpi_arm64` U-Boot to the EFI system partition. The 4B, 400 and CM4 also get
`start4.elf` and `fixup4.dat`. U-Boot starts the existing
`EFI/BOOT/BOOTAA64.EFI` loader. The kernel device tree embedded in the UKI
remains separate. The script verifies the staged files again before writing
and refuses to replace existing firmware.

Run `bash os/tests/raspberry_pi_boot.sh /path/to/systemd-bootaa64.efi` with
mtools, sfdisk, qemu-img, rpm and zstd to exercise each firmware set on
disposable FAT32 images. The test
also rejects damaged firmware, a conflicting configuration and a loader
for another CPU. It needs no physical disk.

These are development images. Before distribution, include the firmware
in signed full-disk provenance and verify cold boot, update, rollback,
display, networking and input on each physical board. The FAT32
test cannot establish any of those device results.
