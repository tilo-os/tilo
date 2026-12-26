# Getting Tilo onto a computer

Guided migration is still under development. USB-free Full Tilo installation and
Connected folders are unavailable.

Tilo can be used in three ways. Pick the least invasive route that answers your
question; a virtual machine is the right first stop for most people.

The website's download page is the authority for current public availability. The
table describes the intended installation routes. Check that the signed
download for your route is available before preparing a disk. Do not substitute unsigned CI artifacts or
guess a release URL.

| Goal                             | What changes                                    | Supported hosts or systems                                                                                      |
| -------------------------------- | ----------------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| Try Tilo in a virtual machine    | One new virtual disk                            | Linux, Windows, or macOS; x86-64 and ARM64 guests                                                               |
| Add the Tilo Desktop session     | Packages and a sign-in option                   | Ubuntu 24.04, Debian 13, Fedora 44, Arch, or NixOS; x86-64 currently (releases build and install-test ARM64, but ARM64 is not a qualified public platform yet) |
| Install the complete Tilo system | A selected physical disk or prepared partitions | Qualified UEFI computers with a matching installer                                                                            |

The exact release platform contract lives in
[`docs/install-contract.json`](install-contract.json). The website consumes the
same contract during a release, so a new target cannot silently appear in only
one set of instructions. A release job that builds and install-tests an
architecture is a workflow fact, not a support claim: the contract stays the
one place that says which combinations are qualified for public release.

## Which computer will run Tilo?

Choose Imager for the computer preparing the drive. Choose the system image
for the computer that will boot it. These can be different computers.

If you already have Imager on the destination computer, choose **Save
hardware report…** on its first screen. In the [install finder](https://tilo.so/docs/install/?mode=os),
choose **Open Imager report** to look up the model locally. The file stays on
your device. You can also search by model without making a report.

- **Snapdragon X Elite**. In Windows, open **System Information** and check
  **System Model**. Development images exist for the Yoga Slim 7x (83ED),
  ThinkPad T14s Gen 6 (21N1) and Dell XPS 13 (9345). The T14s has separate
  LCD and OLED images. If you’re unsure which display you have, stop before
  writing a disk. Windows on Arm runs the ARM64 version of Imager.
  For a Samsung Galaxy Book4 Edge or an Acer Swift 14 AI, search by the
  code on the underside, such as `NP960XMB` or `SF14-11T`. Tilo has no
  boot image for these laptops yet. Keep Windows and its recovery partitions
  intact and [try Tilo in the browser](https://tilo.sh/).
- **Apple silicon (M1 through M4)**. In macOS, open **System Information →
  Hardware** and enter the **Model Identifier** in the install finder.
  If you already boot Linux with m1n1 and U-Boot on that Mac, the finder can
  match an M1 or M2 to its external SSD test image. Keep macOS and Recovery
  intact. If you only have macOS or use an M3 or M4, try
  [Tilo in your browser](https://tilo.sh/) or use an
  [ARM64 installer disk in a virtual machine](../tools/tilo-vm/guide/scenarios.md).
- **Single-board computers**. Check the model and revision printed on the
  board. Development builds cover Raspberry Pi 4B, 400, CM4 Lite on the IO
  Board and Pi 5, Orange Pi 3B and several Orange Pi 5 models, and Radxa
  ROCK 3C, ZERO 3E, ZERO 3W, ROCK 5A, 5B, 5B+, 5C, 5T and 5 ITX.
  The ZERO 3E and 3W need different images. Check for an Ethernet jack on the 3E.
  Keep your working card and use a spare for testing.
  Check the [board identification guide](../os/hardware/README.md#download-a-development-disk)
  before choosing a card. Pi 5 has a separate image for BCM2712 D0.
  Orange Pi 3B v1.1 and v2.1 also need different images.

A hardware profile describes build inputs. Only a published release for
that model establishes release support. A generic ARM64 disk cannot replace
a missing model-specific image.

### Trying a development disk

Use a spare drive, an isolated network and disposable data. The test disks
are unsigned and unencrypted and use a shared login. Keep your regular
system and recovery media intact. **Writing erases the entire spare drive.**

In the [install finder](https://tilo.so/docs/install/?mode=os), choose your
exact model and expand **Test from a spare drive** or **Already boot Linux
on this Mac?** Download the disk image. Under **Check your download**, choose
the saved `.img.zst` file. The browser reads it locally. If the guide asks
for two files, download `SHA256SUMS` from the same section and select both
together. Stop if the check fails. A checksum detects damage. It cannot
confirm who published the disk.

With Tilo Installer built from this checkout, you can also drop the
`.img.zst` and its `SHA256SUMS` together. Keep both original names.
The installer checks the archive and, when the list includes the disk’s
`.img.sha256` entry, the expanded image too.

To open an archive you already checked, use a version of Tilo Installer
that lists **IMG.ZST** under **Drop a disk image here**.

- **Windows** — If you installed the setup EXE, right-click the archive and
  choose **Review with Tilo Installer**. On Windows 11, check **Show more options**.
- **Linux** — Right-click the archive and choose **Open With → Tilo Installer**
  if your file manager offers it.
- **macOS or portable copies** — Open Tilo Installer and drop the archive
  into its window. This also works if the menu action is missing.

The installer unpacks the image to temporary storage and shows the full disk
size before you choose a drive. Opening a file never starts a write.

With a raw disk writer, unpack the archive first and choose the resulting
`.img`. Follow the
[drive size, startup and recovery instructions](../os/hardware/README.md#download-a-development-disk)
for your model.

## Before you start

Tilo is alpha software. Keep another working computer or operating system
available, and open several important files directly from your backup before
changing a physical disk. Disconnect backup and unrelated removable drives
before opening the installer.

For a useful hardware trial, check all of these from the live USB before
installing: display resolution and scaling, keyboard layout, pointer or
touchpad, Wi-Fi or Ethernet, speakers and microphone, suspend and resume, and
every external display you need. A virtual machine cannot prove those things.

## Route 1: virtual machine

Use the installer image matching the virtual CPU architecture. Expand the
`.img.zst`, attach the image read-only as the first disk, and add a separate
blank destination disk of at least 40 GiB. Use UEFI firmware and at least 4 GiB
of memory. NAT networking is sufficient; leave shared folders, clipboard,
physical disks, USB passthrough, and drag-and-drop disabled.

Install only to the blank virtual disk. After Tilo shuts down, detach the
installer image and boot the destination disk. Deleting that virtual disk
removes the trial without touching the host.

## Route 2: add the desktop to Linux

The desktop-session package keeps the existing distribution, display manager,
kernel, bootloader, home directory, and package manager in charge. It adds a
Tilo entry to the sign-in screen. Use the repository and commands in
[`docs/packaging.md`](packaging.md), then save your work, sign out, select Tilo
from the session menu, and sign in with the same local account.

The first login creates or connects your Tilo collaboration identity and then
offers a skippable four-step desktop tour. It does not copy another desktop's
extensions or private settings. To switch back, sign out and select the previous
session. Remove `tilo-session` with the same package manager only after signing
in to another desktop.

Applications already installed by the distribution or Flatpak remain available
from Tilo search, under **Apps** with every other app, and keep using the same
home-directory data. Each one's row says whether it is a Flatpak, an AppImage, a
program or part of the system; Tilo does not retroactively sandbox them.
Fedora's package also installs the rootless Xwayland bridge needed by legacy
X11-only applications; Tilo starts it on demand, one per workspace.

## Route 3: install the complete system

Download Tilo Imager on the computer you are using now:

| Host             | Architectures        | Preferred download       | Package manager                  |
| ---------------- | -------------------- | ------------------------ | -------------------------------- |
| Linux            | x86-64, ARM64        | signed AppImage          | Homebrew formula after promotion |
| Windows 10 or 11 | x86-64, ARM64        | signed setup EXE         | WinGet after promotion           |
| macOS            | Intel, Apple silicon | signed and notarized DMG | Homebrew cask after promotion    |

Choose a USB drive with usable capacity at least as large as the selected
installer's expanded image size. The Imager checks that size against the drive
before writing; the compressed download size is not the required capacity. The
current full installer reserves at least 40 GiB for its live root, plus boot
partitions, and larger payloads increase that requirement. The release catalog
records the required bytes as `image_size`. Compare that number with the drive's
usable bytes; neither a nominal drive label nor the free space in an existing
USB filesystem establishes that the image fits.

The Imager authenticates Tilo images selected from its bundled release catalog,
writes the selected USB drive, reads it back, and can carry account name, host
name, locale, keyboard, time zone, and a Btrfs (recommended), Ext4, or XFS
choice into the live installer. Local image files remain visibly unverified and
write-only even when their filename or volume label says Tilo. Writing the USB leaves
your internal disk alone. If you add folders or a Wi-Fi password, the USB
stores them unencrypted. Keep the drive with you and keep your backup separate.

Boot the USB in UEFI mode and test the hardware. The live installer offers:

- **Erase disk**, which removes every partition from the named destination.
- **Install alongside**, which needs at least 35 GiB in one aligned,
  unallocated region of a GPT disk. Tilo creates a 2 GiB EFI partition,
  a 1 GiB boot partition and an encrypted root of at least 32 GiB there.
  If you already prepared partitions, check the
  [requirements for all three](installer-walkthrough.md#install-alongside).

The live USB installer leaves existing partitions in place. Free space inside
a filesystem doesn’t count as unallocated space. If you need to make room on
Windows, save the BitLocker recovery key, disable Fast Startup and use Windows
Disk Management before booting the USB. Leave the new space unallocated.

The final review names the disk and every partition that will change. Create a
fresh startup secret on the target computer, save the generated recovery key
somewhere else, remove the USB after installation, and restart.

### Reading the USB-free installation preview

This route is still in development. On **Space for Tilo**, check **Total
for Tilo** to see how much room the installation could take. For example,
a **Base size** of 64 GiB plus up to 42 GiB for setup needs up to 106 GiB
on disk. After your first sign-in, the setup space becomes available for
your files.

The bar shows the proposed layout of the whole disk. **Existing partitions**
includes your current system and any recovery partitions. **Unallocated**
shows the space left outside all partitions after setup. This space may be
spread across several gaps. Free space inside your current system is separate.

Setup suggests a smaller base size if that lets you keep your existing
partitions unchanged. If you increase the size, check the description
below the slider. It shows which partition would shrink and its size
before and after installation.

When only part of the slider range fits in unused space, **Max without
resizing** shows the largest base size that keeps every partition intact.
For example, choose **Use 49 GiB** to reach that limit from either side.
At the limit, the size appears in place of the button. If every size
requires shrinking a partition, go back to leave your disk unchanged.

Setup remembers a size you choose and checks the disk again when you
return. If that size no longer fits, setup suggests a new one. Check the
total and the partition sizes again on the review screen before installing.

## First login

### I already use Tilo

Choose **Use my existing Tilo identity** to return to your workspaces.
If you can’t paste a code on the new computer, you can use a drive.
On the device where you created your identity, open **Settings** →
**Devices and access** → **Back up**. Save the encrypted identity backup
to the drive and keep the passphrase separate. Connect the drive to your
new computer, choose **Restore from a backup**, then **Browse**. Select the
file and enter its passphrase.

If you can paste a code privately, use your other device directly.

1. Choose **Use a code from another device** on the new computer.
2. On a signed-in device, open **Settings**. Under **Devices and access**,
   choose **Add a device**. Keep that device online.
3. Paste the one-time code on the new computer within 10 minutes. Press
   **Enter** or choose **Join**. Keep the code private. Anyone who has it
   can sign in as you. If you already used a code in Imager, get a fresh one.
4. When setup welcomes you back, choose **Pick up where you left off** to
   see recent changes in Activity. If some records haven’t arrived yet,
   check **Devices and access** for the device Tilo is waiting for.

If you can’t reach another device, choose **Enter your recovery key** for
your 24 words or **Restore from a backup** for your encrypted identity file
and its passphrase. Both recover your identity. Your files still need to
come from a device holding your workspace or a separate data backup.

### This is my first device

Choose **Create a new identity**. Write down your recovery key or save an
encrypted identity backup on another drive. Keep the passphrase separately.
If you lose your only device, you’ll need a way to recover this identity.

### Explore the desktop

The optional tour teaches the navigation model:

1. **Move** through a horizontal strip of windows.
2. **Arrange** strips inside workspaces.
3. **Share** a workspace deliberately and review its permissions.
4. **Begin** by opening Migrations, Accounts, Assistant or the Store.
   Choose **Enter Tilo** to go straight to your desktop.

You can reopen it later by searching for **Desktop tour**. Start with Personal,
open Notes from search, create one note, move between its window and Files, and
open History once. That short loop exercises search, the strip, app state, and
undo without asking you to configure collaboration first.

## Bring over bookmarks and mail

In development builds with **Migrations**, open the workspace where you want
your data to live. Choose the browser source if it’s available.
Review **People and access** before importing saved sign-ins, especially in a
shared workspace. Choose what to copy, then select **Bring in**.

When the import finishes, the counts show what arrived. **Open Browser**
opens Tilo’s browser, where you can find your imported bookmarks.
**Import details** shows the source and any recorded runs you can undo.

You can stop there. A browser sign-in doesn’t grant access to mail.
Under **Continue in Tilo**, choose **Add Google mail** or **Add Microsoft mail**
if offered. If the browser saved several addresses for that provider, enter the
one you want to use. Check the address and workspace before signing in on
the provider’s page. Granting access lets the
workspace read, send and delete mail. You can cancel a pending sign-in or add
accounts later in **Settings → Accounts**.

## If something fails

Do not repeat a disk operation until you understand whether the destination was
changed. Keep the installer transcript and exact error. The complete recovery,
rollback, alongside-install, and first-boot acceptance steps are in
[`docs/installer-walkthrough.md`](installer-walkthrough.md); developer setup is in [CONTRIBUTING.md](../CONTRIBUTING.md).

## Staying current, and development builds

An installed device updates itself from the channel it follows: stable releases, or
main's development builds on a device installed from a development image.
**Settings → Updates** chooses the channel.
