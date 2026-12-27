# Tilo installation: download to first login

Guided migration is still under development. USB-free Full Tilo installation
and Connected folders are unavailable.

This is the user journey and the release acceptance checklist for Tilo Imager
and the live installer. A release is not complete unless the walkthrough works
on Linux, Windows, and macOS with a real removable drive, and then in a UEFI VM
for both erase-disk and alongside installation.

For the shorter user guide, start with [`getting-started.md`](getting-started.md).
The machine-readable platform and requirement source of truth is
[`install-contract.json`](install-contract.json); release tooling copies that
contract to the website only after the matching artifacts pass promotion.

## Before downloading

Back up the computer. If this is your only signed-in Tilo device,
[save your identity backup](#keep-your-workspace) on a separate drive.
You’ll need it to reopen your workspaces after erasing this computer.

For a Windows dual boot **from USB**, save the BitLocker recovery key,
turn off Fast Startup, and use Windows Disk Management to shrink Windows. Leave
at least **35 GiB unallocated** in one region. Tilo creates a 2 GiB EFI System
Partition, a 1 GiB boot partition and an encrypted root of at least 32 GiB. It intentionally does not
resize NTFS: Windows understands BitLocker, hibernation, and its recovery
partitions better than an offline Linux tool can.

Before the shrink window, open one Administrator PowerShell in the repository,
keep it open for the coordinated Windows preparation, and run the read-only
preflight. Retain its JSON beside the installation record:

```powershell
PowerShell -ExecutionPolicy Bypass -File .\scripts\windows-dual-boot-preflight.ps1 `
  -OutputPath .\windows-dual-boot-preflight.json
```

The report records the Windows-supported shrink limit, the latest NTFS shrink
analysis event, paging and hibernation state, shadow-copy storage, BitLocker,
Secure Boot, and Windows Recovery. A large amount of free space does not prove
that the partition can shrink by the same amount: an allocated extent near the
end of NTFS can set a much smaller supported limit.

Keep normal automatic paging active during image preparation. If an immovable
page file limits the final shrink, close applications and virtual machines,
checkpoint its exact configuration, disable paging only for the short shrink
window, and reboot before measuring again. Restore the checkpoint and reboot
immediately after the shrink. Running build workloads without active paging is
not a safe steady state.

The helper makes that exceptional preparation explicit and reversible. Run it
only after image assembly and VM work have stopped:

```powershell
PowerShell -ExecutionPolicy Bypass -File .\scripts\windows-dual-boot-preflight.ps1 `
  -PrepareShrink -CheckpointPath C:\tilo-handoff\windows-shrink-checkpoint.json
# Reboot, then run the default read-only report again.
```

After the supported Windows shrink, restore the recorded paging configuration
and reboot:

```powershell
PowerShell -ExecutionPolicy Bypass -File .\scripts\windows-dual-boot-preflight.ps1 `
  -RestoreWindowsState `
  -RestoreCheckpointPath C:\tilo-handoff\windows-shrink-checkpoint.json
```

Disabling hibernation with `powercfg /hibernate off` also disables Fast Startup
and removes `hiberfil.sys`; it is reversible with `powercfg /hibernate on`.
Do this before the final supported shrink measurement, then keep Fast Startup
off while dual booting. Use Windows' `defrag C: /X` only when the shrink event
shows that free-space consolidation is useful. Do not repeatedly optimize the
volume when the limiting extent has not changed.

Do not delete the NTFS change journal, restore points, or shadow copies as a
generic preparation step. Those operations discard history or recovery state.
If the shrink event names one of them, review the affected consumers and take
that action explicitly in the final shrink window. Never use an offline Linux
tool to shrink a BitLocker-protected Windows volume.

Changing UEFI boot files, Secure Boot keys, or boot order can cause BitLocker to
ask for its recovery key even when the Windows partition was not modified.
That prompt is a security feature, not data loss.

## Download and launch Tilo Imager

Download the signed Tilo Imager from the landing page or Tilo release page. The
release matrix is Linux x86-64/ARM64 (Flatpak, AppImage, portable tar,
Homebrew), Windows x86-64 (setup EXE, standalone EXE, WinGet), and macOS
x86-64/Apple silicon (DMG, app zip, Homebrew cask). Verify the published
SHA-256 digest before launching it. Never use
an imager or OS image obtained from a mirror whose digest is not listed by Tilo.
Each signed host installer embeds the same release catalog. It names the
architecture-matched compressed live installer by immutable tag and includes
SHA-256 digests for both the downloaded archive and expanded raw disk image.
The Imager caches and verifies both before allowing the medium to be written.
The cross-platform build workflow also emits digests, but its unsigned CI
artifacts are for validation only: they must not be presented as production
downloads. Code signing on Linux and Windows and signing plus notarization on
macOS are release checks performed with protected release credentials. An
`imager-v*` tag fails rather than producing a release artifact if any required
credential is absent; see `apps/imager/packaging/README.md`.

- On Linux, open the AppImage or run `./tilo-imager` from the extracted
  archive to start guided setup. To write an image directly, choose **Write
  a disk image** in the desktop menu or run `./tilo-imager --write-media`.
  Flatpak can prepare a removable drive. Use the AppImage or archive for
  installation alongside Linux when the release and computer support it.
- Windows: launch Tilo Imager and accept the Administrator prompt. The app uses
  `Get-Disk`, takes only the chosen physical disk offline during the write, and
  brings it online afterwards.
- macOS: launch the notarized app and authorize its administrator prompt. The app lists only
  external physical media, unmounts the selected disk with `diskutil`, writes
  through `/dev/rdiskN`, verifies it, and ejects it.

Open Imager on the computer you want to check. On the first setup screen,
choose **Save hardware report…** and pick a new file name. Cancelling the
picker skips the scan. Imager saves the model and device details locally
without administrator access and leaves existing files untouched. Review
the report before transferring it to the computer preparing the installer.

From a terminal you can also run
`imager --hardware-report hardware.json`. On a Mac with Imager in Applications, run

```sh
"/Applications/Tilo Imager.app/Contents/MacOS/tilo-imager" --hardware-report hardware.json
```

To check availability before preparing a drive, choose **Open Imager report**
in the [install finder](https://tilo.so/docs/install/?mode=os). Your browser
reads the JSON file locally. If it recognizes the model, it shows the
matching guidance. For a ThinkPad 21N1, check your order details if the
finder asks which display you have. A catalogue match alone cannot verify
that a particular image will boot.

On the preparing computer, choose **On another computer** in guided setup.
Choose **Import hardware report…** and select the file. If you don’t have
a report, choose **Enter manually** and use the other computer’s system
information. Check the processor architecture before continuing.

If Imager stops before you pick a drive, check the model it found. Use
**Choose another file…** if you opened the wrong report. The destination
checks its own hardware again before installing.

For a Mac, Snapdragon laptop or single-board computer that needs special
boot files, choose **Open installation guide** or scan the QR code with
your phone. Both open the same page without sending your report. If you
see **Open driver export guide**, keep Windows installed on the laptop
until you’ve saved its drivers and verified the export.

On macOS the report includes
the model identifier, chip and native architecture, without testing peripherals.
On Linux, Imager can also identify M1–M4 Macs from the board and chip in the
running device tree. It keeps the Linux device observations. An existing EFI
boot menu on that Mac does not establish that a new image can start there.
An Apple silicon Mac can prepare media for another computer, but the current
generic ARM64 image cannot boot that Mac.

On a Snapdragon laptop, check the model and processor together. If you’re
preparing the drive on another computer, copy the processor name from
Windows System Information into the variant field. A part number such as
`X1E-80-100` is enough to rule out generic USB media. Only a Lenovo
firmware product ID of **83ED** selects the Yoga Slim 7x image. A device
tree that names the Yoga does not establish that ID.

For Raspberry Pi and Orange Pi, use the [board guide](../os/hardware/README.md)
to identify the exact model and revision. A report can name the board even
when its firmware supplies no PC model fields. It cannot establish which
carrier board, processor stepping or boot firmware is physically present.
Imager also recognizes Raspberry Pi 3 Model A+, B and B+ and Zero 2 W
device trees. There’s no Tilo image for those boards. Selecting ARM64
on its own won’t make a generic installer boot on them.

In **Tilo releases**, choose the image for the computer that will boot the
USB drive. For example, use the ARM64 build of Imager on an Apple silicon
Mac to write an x86-64 image for a supported Intel or AMD PC. Check **Made
for** before confirming the write. A model-specific image is only for that
model. Check the tested hardware list even when the processor matches.

If you already have an image, choose a local
`.iso`, `.img`, or `.raw` file using the operating system's own file dialog.
Local files are always labelled **Local · unverified** and written as-is; a
Tilo-looking filename or ISO volume label never grants official status or setup
profile access. Only an image selected from the authenticated bundled release
catalog is labelled **Official · verified** and can be pre-configured.
Insert a removable drive, refresh, select it, and inspect its model, capacity,
and current partitions. Internal and running-system disks are hidden behind
additional acknowledgement. The confirmation page requires the exact device
name. Immediately before opening the device, Tilo probes it again and refuses if
its stable hardware/media ID, capacity, model, removability, or system-disk
status changed. Writing is followed by a byte-for-byte readback; “Complete”
means that verification succeeded, not merely that the write call returned.

Everything currently on the selected installation medium is erased.

### Take folders with you on the installer drive

When writing a verified official installer, open **Bring from this computer**
and choose **Add a folder…** for each folder you want to take. Keep the
originals until you have checked your files on the new computer.

Close apps that are still saving files in those folders. Before writing,
Imager checks the space again, including the setup files. If the folders
have grown too large, the drive stays unchanged. Remove a folder from the
selection or choose a larger drive.

**The installer drive holds an unencrypted copy.** Anyone with the drive
can read it. Keep the drive with you and leave sensitive folders off it.

On the new computer, open **Migrations** and choose **Import from a drive**.
Look for the old account name and operating system. Check **People and access**
before opening the review. Choose which folders to copy into the workspace,
including any custom folders. You can do this offline. To import browser
history or connect accounts, use those sources separately.

### Customize the installer

For a verified official Tilo image, Customize collects the non-destructive
install profile before the medium is written: account name, host name, locale,
keyboard, time zone, and an explicit Btrfs (recommended), Ext4, or XFS
filesystem choice. The imager writes a checksummed, secret-free profile into a
fixed reserved block on the medium and reads it back during verification. Before the
live UI starts, a privileged one-shot service extracts and verifies that block;
the installer validates every field independently, retains every sound value,
and starts at the first missing or local decision. A missing required or invalid
value opens only the screen that can repair it; an omitted optional full name
remains a valid choice. Disk selection, erase/alongside
choice, a fresh account/startup secret and recovery-key acknowledgement remain
on the target computer. Network and optional hardware-key setup remain
available from the normal step trail. The Review screen shows the resulting
choices before any destructive operation.

Language and locale choices come from the same catalog compiled into both
applications and installed on the live system. The target-side repair is a
bounded chooser rather than free text, and the privileged installer checks the
immutable catalog again before writing `locale.conf`; a plausible but
unsupported locale cannot silently fall back to English after first boot.

The current host bundles keep the Imager UI unprivileged. Only after the target
and destructive warning are confirmed does the operating system authenticate a
short-lived writer mode. Its request contains no profile secret, is bound to a
digest of the reviewed operation, and revalidates and locks the selected device
before writing and reading it back. The Flatpak instead asks the host's
root-owned UDisks2 service for one polkit-authorized, exclusive descriptor to
the reviewed removable drive. It has no `/dev`, host-filesystem, or arbitrary
host-command permission; writing and verification use the same engine as the
native packages.

### Keep your workspace

If Imager goes straight to the computer name, you'll set up your identity
at first login. You don't need to install any extra tools. Before you erase
a drive, copy any files that exist only there to another drive.

On Linux hosts with the `tilo` command available, **Your Tilo identity**
lets you start early. Choose **Later** to wait until first login, or choose
how to sign in now.

- **Sign in** if you already use Tilo. On a signed-in device, open
  **Settings** and choose **Add a device** under **Devices and access**.
  Keep that device online. In Imager, enter the one-time code on
  **Add this computer** and choose **Sign in** within 10 minutes.
  Keep the code private. Anyone with it can sign in as you.
  If you use this method again at first login, request a fresh code.
- **New to Tilo** lets you start a workspace now. Enter the name others
  will see and choose **Create my identity**. The new identity stays
  on the current system. **Back it up before writing the drive.**

On **Before you install**, choose **Back up your identity**. If you created
your identity while setting up this computer, you can also do this on the
final review screen. Either shortcut opens **Settings**. In **Devices and
access**, choose **Back up**.
Save the encrypted file on a different drive you can reach after installation.
Keep the passphrase separately and wait for Tilo to verify the file.
This backup restores your identity. Save your files separately.

If you signed in while setting up this computer, the final review offers
**Back up your files**. This opens **Backups**. Opening the app doesn’t
start a backup.

1. Choose **Set up a backup** or open an existing plan. Choose a different
   drive or cloud storage that you can reach after installation.
2. Check **What it keeps**. Make sure the plan includes what you imported.
3. Choose **Back up now**, wait for it to finish, then choose **Check**.
   Resolve any errors before installing.

Keep a separate copy of anything still outside Tilo, including files you
haven’t imported. Keep the original drive until you can open your files
on the new system.

At first login, choose **Use my existing Tilo identity → Restore from a backup**.
Open the saved file and enter its passphrase. If you still have a signed-in
device, you can choose **Use a code from another device** instead.
See [first login](getting-started.md#first-login) for the recovery key and
other sign-in options.

## Boot the installation medium

Reboot and choose the USB drive in the firmware's one-time boot menu. Keep UEFI
mode enabled. The live installer asks for keyboard first, then optional network,
disk method, account, filesystem/encryption, and a final review. No OS download
is required: installation uses the signed image on the medium.

On a laptop, connect its charger before beginning. If Tilo can definitively see
that the machine is discharging below 25%, Review explains the problem and the
destructive install does not start. Plugging in is enough: press **Begin
Install** again and the installer rechecks power immediately. Desktops, virtual
machines, charging systems, and hardware without a trustworthy battery reading
are not blocked.

### Erase disk

This removes every partition and operating system on the selected disk. The
review page names the exact disk and repeats the impact. Use this for an empty
computer or when Tilo will be its only operating system. Installation remains
disabled until you type the displayed device name exactly; changing the disk or
switching install methods clears that confirmation.

### Install alongside

This preserves the GPT and existing OS partitions. The guided path is offered
when the disk has an aligned, unallocated GPT extent of at least 35 GiB. When
several extents are eligible, choose one explicitly. Changing that choice clears
the destructive confirmation. The review names the exact extent and the new
2 GiB Tilo ESP, 1 GiB boot partition and encrypted root of at least 32 GiB.
The privileged backend locks the disk and revalidates its hardware
identity, GPT UUID, logical sector size and each partition’s PARTUUID, start
and size. It then adds the three partitions, leaving existing ones intact.

If power is lost after the new GPT entries become durable, a fresh installer
does not automatically format or reinitialize them. Partition names, labels,
UUIDs, checksums, and other records on the destination are all writable by an
attacker, so none can authenticate that Tilo created the partitions or that the
owner approved erasing them. The failure screen clears the selected target and
returns to storage review. Use the recovery console to inspect or remove the
partial installation before starting again. Tilo deliberately does not turn a typed
device name into authorization to reuse an otherwise ineligible target.

This means an interrupted encrypted alongside install may require explicit
manual cleanup. Automatic restart recovery needs a transaction proof held
outside the writable destination and a reproducible recovery factor established
before the first partitioning write. Until that architecture exists, Tilo fails
closed instead of presenting an unsafe or misleading Resume action.

For the expert path, prepare one of each on the same GPT disk. Leave all
three unmounted.

1. A healthy FAT32 EFI System Partition of at least 2 GiB with 1 GiB free.
2. An unformatted Linux filesystem partition of at least 1 GiB and less
   than 32 GiB for boot.
3. An unformatted Linux root partition of at least 32 GiB.

Check the three partitions in the review. The privileged backend checks
device ancestry, GPT types, sizes, mount states, signatures, FAT health and
EFI free space. It formats the root and boot partitions and adds files to the
EFI partition without formatting it. Small Windows/Linux EFI
partitions are deliberately ignored: they cannot hold Tilo's rollback, staged
update, and repair boot images safely. If anything changed since discovery,
install stops. Automatic filesystem shrinking is rejected; free-space choices
are never guessed when more than one extent is safe.

Encryption remains available in alongside mode. Tilo uses LUKS2 for its root;
Windows/macOS partitions retain their own protection. A recovery key is always
created and verified. On a Secure Boot + TPM2 machine whose exact target UKI and
PCR11 policy carry the release authority's signatures, setup accepts a short
numeric PIN and binds the key to that release measurement plus the machine's
PCR7 platform state. If any prerequisite is absent or changes during setup, it
requires a strong ordinary boot passphrase instead; it never creates a PCR7-only
or weak passphrase slot. FIDO2 can be enrolled as an additional convenience
factor, never a replacement for recovery. Save the displayed recovery key away
from the computer before rebooting.

### Choosing a system at startup

If you reuse an EFI partition that holds a Windows or Linux loader Tilo
recognizes, you can choose that system at startup. Tilo uses the built-in
Windows Boot Manager entry when available. When there is no existing
systemd-boot configuration, the menu appears for five seconds. Use the arrow
keys and Enter to choose a system. If you already configured a timeout or
hid the menu, your setting stays in place.

If the other system has its own EFI partition, choose it in your computer's
firmware boot picker. Tilo leaves that partition alone.

### What the automated dual-boot check proves

The native release VM runs both prepared and guided alongside installs against
a GPT containing an NTFS filesystem, a Linux filesystem, and a foreign ESP. It
checks their partition identities and bytes before the first target boot and
again after desktop acceptance. The prepared disk starts with two EFI test
applications built for the machine's architecture and no menu configuration.
The check verifies that installation adds a countdown,
waits for both operating systems to appear in the menu, and selects each by
number on a separate boot. Each application must display its own success
message on the firmware screen. This test does not cover opening a hidden menu.

That controlled execution proves that Tilo preserved executable EFI bytes and
that its same-ESP shortcuts are selectable. It is not evidence that Windows or
a complete foreign Linux distribution booted, and the evidence records both of
those claims as false. The controlled applications are unsigned, so their menu
execution is not treated as Secure Boot acceptance. Guided mode deliberately
uses a separate Tilo ESP; the check proves the foreign ESP is byte-identical and
that no invalid cross-ESP shortcut was created, but does not invent a firmware
entry for the synthetic fixture. A release or hardware acceptance still needs
an installed, licensed Windows system and a real Linux installation, their
native signed loaders, the machine's real firmware picker, and—where enabled—
BitLocker/recovery and Secure Boot observations.

### Staged installer on the same disk (USB-free)

This path is not yet released (see the status note at the top). When Tilo
Imager stages the live installer onto the computer's own disk, the firmware
starts it once through `BootNext`. Before the greeter starts,
`tilo-staging-handoff detect` reads the firmware's `LoaderDevicePartUUID`,
mounts that ESP read-only, and publishes `/EFI/tilo-staging/handoff.json` to
the installer only if the handoff names that same ESP. The live root grows to
its partition first, so the download is only the used size of the installer.

Before staging, [check the disk preview](getting-started.md#reading-the-usb-free-installation-preview).
On a test disk where the default size would shrink the current system but
a smaller installation fits, verify the suggestion keeps all partitions
unchanged. Reduce the base size by 1 GiB. **Unallocated** should grow by
1 GiB while **Existing partitions** stays the same. Choose the size beside
**Max without resizing** and verify the original amounts return.
Increase that size by 1 GiB and check that the preview shows a resize.
Return to the limit and confirm on the review screen that the installer
will leave the existing partitions unchanged.

After the restart, **Install Tilo alongside Windows** or **Install Tilo
alongside Linux** shows the selected drive. Check the space against the
amount you set aside. For example, a 64 GiB plan gives you 61 GiB of
encrypted storage and uses 3 GiB for the boot partitions. If any saved
settings need your attention, the installer tells you which ones.

**Return to Windows** or **Return to Linux** restarts into your existing
system. You can do this before installation starts or after a failure.
Open Imager there to try again or remove the temporary installer.

The disk running the installer is eligible only for the guided plan in
the space Imager left unallocated. The backend refuses requests to erase
that disk or use prepared partitions on it.

`tilo-install --internal-handoff` re-derives every fact itself instead of
trusting the UI copy: the live ESP and root are exactly the staged partitions
(by PARTUUID, type and extent), the disk GUID and size match, only the two
staged partitions are mounted, and the guided extent is exactly the staged
target extent, still unallocated. The new Tilo ESP starts at the beginning of
that extent and the root ends exactly where the staged installer begins.

After a successful installation, and only then, the backend restores
`BootOrder` as for any alongside install, deletes the staged `Boot####` entry
only while its device path still names the staging ESP, and sets `BootNext` to
the installed Tilo so the next restart starts it once while Windows or Linux
stays the default. It also records the staging identities in the target's
`/var/lib/tilo/staging-reclaim.json`. After the first user session,
`tilo-staging-reclaim` verifies every recorded identity, deletes the two
staging partitions and grows the adjacent Tilo root partition. If the
encrypted volume needs another unlock to grow, the extra space becomes
available the next time you start Tilo and unlock the disk. You can keep
working until then. The service leaves the partitions alone if their
identities differ from the record. After an interruption it resumes from
the disk's actual state.

To rehearse a USB-free installation on Fedora, run
`t test internal-install-cycle-aarch64` or
`t test internal-install-cycle-x86_64`. Each uses native KVM, a development
installer and a Fedora Cloud Base image pinned by SHA-256. The guest starts
with at least 120 GiB of unallocated space after its root partition.

1. Imager stages the bundle on the disk Fedora is using. The test verifies
   the staging partitions and the firmware entry for the guest architecture.
2. BootNext starts the staged installer. The test drives the installer through
   its published actions and checks the review screen and disk plan.
3. Tilo completes first sign-in, reclaims the staging partitions and shuts
   down through the installed account.
4. A cold boot without BootNext must start Fedora again with its boot order,
   ESP loaders and partitions unchanged.
5. Fedora selects the new Tilo entry for one boot. After unlocking the disk,
   the test checks that the LUKS header and mapping fill the root partition
   and that Btrfs uses the whole mapping.

Separate scenarios interrupt and resume a write, remove a staged installer,
and verify that Imager refuses to overwrite another system’s pending boot.
Each starts from a fresh disk overlay and uses its own SSH key. The prepared
Fedora disk, exported bundle and matching Imager executable can be reused
between runs. See [release operations](imager-release-operations.md) for
the separate checks on the distribution medium and signed package.

## Account setup and first boot

The account password and mandatory disk passphrase stay outside collaborative document
state, travel to the backend on standard input rather than the process command
line, and are cleared from the live UI at installation start. The backend writes
only a salted password hash into a private, atomic first-boot seed. It also
restores the normal greeter, removes installer-only sudo/SSH state, and safely
copies eligible NetworkManager profiles.

When installation completes, remove the USB drive if you used one, then reboot.
The signed UKI shows the Tilo splash directly—routine boot chatter stays on the serial journal,
and fatal errors still replace the splash. Select Tilo from
the firmware menu if it is not already first. Unlock the disk, sign in with the
new account, and finish the desktop's onboarding. Choices already completed in
the Imager or installer are applied without asking again. The installer keeps
the offline image you chose. Once you’re online after first boot, Tilo checks
for signed updates.

For dual boot, reboot once into the other operating system too. A BitLocker
recovery prompt is possible after the firmware change. Confirm both operating
systems boot before deleting backups or recovery media.

For a Windows-direct install that used a one-time `BootNext`, Tilo can be
added to the persistent firmware picker after its first healthy boot while
Windows remains the default.

### Pick up where you left off

If you created an identity in Imager, choose **Use my existing Tilo identity**
and restore the [backup you saved](#keep-your-workspace) with its passphrase.
Creating another identity would start a separate workspace.

If you already use Tilo on another device or at tilo.sh, choose **Use my
existing Tilo identity** and link the device or restore an encrypted backup.
Check that you see the workspace you expect before
you copy files into it. Each workspace has its own members and permissions.

If you don’t have an identity yet, choose **Create a new identity**. Save the encrypted
backup somewhere you can reach if you lose this computer. If you skip this
step, you can return to **Devices** later.

After linking a device or restoring an identity, **Welcome back** offers
**Pick up where you left off**. This opens Activity in the current workspace.
Check for a recent edit from your other device before importing files again.
Restoring your identity alone doesn’t restore the files in a workspace backup.

On **Make Tilo yours**, choose what you want to do first.

- **Bring your things over** lets you review sources and choose what to copy.
  If Tilo found your old system, the option names it. Check the destination
  workspace and who has access before importing personal files.
- **Connect your accounts** keeps mail, calendars or cloud storage available
  through the workspace. You can skip any account.
- **Get help from Assistant** opens a guide you can use without a model.
  If you linked another device, choose **Review recent changes** to see
  what’s already in this workspace before copying files. If Tilo is waiting
  for keys, keep your other device online and open **Identity and devices**
  for details. The suggested question stays in the draft until you send it.
- **Choose apps in the Store** opens the catalogue. After linking or restoring,
  you can find this option at the end of the tour.

Choose **Continue to desktop** to start on your own, or **Take a tour** to
learn how to find apps, arrange windows and share a workspace. On small
screens, scroll past the Store to find the tour. Its last page offers the
same four choices. Choosing one opens the app so you can review what happens
next. You can reopen the tour by searching for **Desktop tour**.

### Copy from an old drive

If you already use Tilo, check for a recent edit in the destination
workspace first. You may already have the files you need. For just a few
documents, copy them from the drive in **Files**. If you can’t find
**Migrations** in an existing workspace, ask its owner to check whether
the app is available there.

In **Migrations**, choose **Open a drive in Files** and open the drive.
Return to **Migrations** and choose **Find sources**. If you already see a
list of sources, open **Import from a drive** directly. If the drive is
missing, choose **Open Files** there, open the drive and return to **Scan drives**.

Check **People and access** before choosing a profile. The list of profiles
stays on this device. Choosing one makes its review visible in the workspace,
including folder and account names, even before you copy anything.

Match the name, operating system and drive to the profile you want. Use
**Scan drives** if you connect another drive. Tilo preselects familiar
folders. Choose **Clear selection** to start with nothing checked. Select
any Thunderbird accounts, address books or calendars separately.

Each folder listed separately has its own checkbox. For example, if
**Outlook archives** appears under its own name, selecting **Documents**
leaves those archives behind unless you select them too. Check the selection
count and **Who has access?** before choosing **Bring in**.

On a Linux drive, Tilo checks the profile’s folder settings for names like
**Dokumente** and paths like **Work/Notes**. Choosing **Work/Notes** copies
only that folder into **Work**. Choose **Work** to include its other files
too. Check the selection if you kept files outside your home folder or used
links to another drive. Tilo doesn’t follow those links.

If you unplug the drive, reconnect it before resuming. Use **Choose another
profile** to start a separate review.

When you import into a workspace folder mounted on this computer, Tilo
compares the contents of files that share a path. Identical files count as
already here. If the contents differ, Tilo leaves both originals alone and
reports the conflict. To keep both versions, rename the workspace copy in
**Files**, then choose **Try again** in **Migrations**. For example, rename
`Notes.txt` to `Notes from Tilo.txt` so the drive's copy can arrive as
`Notes.txt`.

Undo keeps files you edited after import. It also keeps files from older
imports that recorded only file sizes. Check the imported files and any
items left out before erasing the old drive.

### Connect a mailbox

In **Migrations**, choose **Find sources** if this is your first import.
Open **Mail** in the list and check **Who has access?** before you add
personal mail to a workspace.

- For Gmail or Google Workspace, choose **Google**. For Outlook or Microsoft
  365, choose **Microsoft**. Enter the mailbox address and sign in on the
  provider’s page. Return to Tilo and choose **Check sign-in**. If the address
  is wrong, choose **Change address** to cancel the pending request first.
- For a mailbox that uses IMAP with a password, choose **Other mail account**.
  Enter the email address, then the password. If you edit the address, enter
  the password again. Check **People and access** before choosing **Connect
  mail**. Once sign-in succeeds, Tilo saves the password in the workspace
  vault and starts syncing the mailbox.

You can connect mail without importing any browser data.

### Copy files from Nextcloud

Open **Nextcloud** in **Migrations**. Check **People and access** first.
People in the workspace can see file names as soon as you review the drive.
If the right drive is already connected, select it to review its files.

For a new connection, enter the server’s HTTPS address and your username.
In Nextcloud, open **Settings → Security** and create an
[app password](https://docs.nextcloud.com/server/latest/user_manual/en/session_management.html)
for Tilo. Enter it in **Migrations** and choose **Connect**. If you edit the
server or username, enter the app password again. Review the files before
choosing what to copy.

### Bring over browser data

On a development disk with a shared login, use a disposable browser profile
and test accounts only. Keep personal data and real sign-ins off these disks.

Check **People and access** before reviewing a browser. The review shares
profile names, folders and counts with the workspace. If two profiles have
the same name, use the folder beside each name to tell them apart. For
example, the Firefox installed through Flatpak uses a folder under
`.var/app/org.mozilla.firefox`. If a profile disappears, reconnect the
drive and use **Look again** to review your choices.

For local browsers, choose **Quick select → Bookmarks only** to select saved
pages across profiles and clear any history, passwords or website sign-ins
you previously selected. Review the checkboxes before choosing **Bring in**.
To copy from just one profile, check only its **Bookmarks** row.
Passwords go into the workspace vault.
Sign-ins can open sites without asking for a password, and some services
such as Slack can become workspace accounts.

After the import, check the counts. Items already in the workspace are
counted separately. Choose **Bookmarks** to open Browser and try a saved
link, or **Passwords** to open the vault. If the counts have no arrows,
open those apps from the desktop. To check which profile you imported,
expand **Import details**. Keep the original until you’ve checked the
items you need.

If you imported sign-ins, Tilo can suggest accounts from those sites to
the workspace. If you also imported passwords, a suggestion can include an
email address. Choose **Add Google mail** or **Add Microsoft mail** and check
the address and workspace. Sign in with the provider to grant access to mail.
You can skip this and use **Settings → Accounts** later.

### When you set up Tilo through an agent in a browser

Keep the tab you used for setup open when you start the agent. Pairing the
computer and giving a program permission to act are separate steps. The setup
tab listens for requests from that computer for ten minutes. Check the computer
and program names. Choose **Allow once** for the process you just started, or
**Decline** if you don't recognize it. Starting another process can prompt you
again.

A browser sign-in asks to add a device to your identity. Only approve it if
you just started signing in on that browser.
