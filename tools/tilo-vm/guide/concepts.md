# Concepts

**VM.** A Tilo dev image (production image plus its device steps, sshd, toolchain)
running under the host's native hypervisor. Humans watch it in UTM, Hyper-V
Manager or virt-manager (libvirt's QEMU/KVM user session). One VM is shared
by several agents.

**Branch.** A new VM that starts as an exact copy of another one and then
goes its own way: `tilo-vm vm branch <source> <new>...`. Set one box up once
(git and SSH keys, the `t` token, model API keys, logins), then branch as
many VMs off it as you need; each starts fully configured. The source must be
off (`--stop` shuts it down cleanly first). On libvirt and WHPX tilo-vm
freezes the source's disk as a read-only **base** in `bases/` beside it and
records it in `vms.toml`; the source and every branch then get a
copy-on-write child of that base, so branching a 50 GB box takes seconds and
copies nothing, and no VM ever sees another's writes. Branching a branch
freezes its disk into a base over the first. A base is deleted only when no
VM (and no other base) uses it, so `vm rm` of the source or of any branch
never breaks the others; `tilo-vm vm list` shows what each VM was branched
from and which VMs use each base. On UTM each branch is a UTM clone of the
source, which UTM makes copy-on-write (an APFS clone of the VM bundle), so no
base is kept. Hyper-V and the qemu adapter refuse to branch.

What carries over is the whole disk: home, keys, vaults, settings, installed
apps, and the root SSH key tilo-vm uses (each branch has its own copy of the
key file). What is new for each branch is its name, its hypervisor identity
(a libvirt domain UUID, which is also the SMBIOS system UUID the guest reads
from `/sys/class/dmi/id/product_uuid`, or UTM's new clone UUID, passed to the
guest the same way; a MAC; on WHPX QEMU's `-uuid`), and its SSH port. The
UUID is unique per VM and the same at every boot of it. On first boot the
guest sees that `product_uuid` differs from the one recorded beside its
device key, so it knows it was branched and gives itself a new device
identity, keeping its secrets; the source keeps its UUID and so its identity.

The guest records that UUID only when it boots an image that has
`tilo-device-branch.service`. A source that never booted such an image has no
record, so its branches would all keep its device key and be one device.
**Boot the source once on a current image before you branch it** (`tilo-vm
vm start`, or `tilo-vm vm upgrade` and let it reboot). tilo-vm cannot see
which image a stopped VM last booted, so it does not check this for you.

A workspace admits a new device only through its host, and the source hosts
the workspaces it made, so `vm branch` boots the source and each new branch
once, waits until the branch re-keyed and those workspaces took it in, and
stops them again (`--no-admit` skips it; the quickstart's "Set up once,
branch many" says more). A branch tilo-vm has not seen taken in is marked
`awaits_host = "<source>"` in `vms.toml`.

**Account.** Your private piece of a VM: Linux user `tds-<account>`, session unit
`tilo-account-session@tds-<account>` (the image's own login for an account
without a greeter), and an ordered list of layers. Your default account
is named after your branch; `TILO_VM_ACCOUNT` or `account = "<name>"` in the
worktree's `.tilo-vm` picks another. An account's layers
overlay `/usr` for its session and its user services only; other accounts and
the VM itself do not see them.

- `headless`: the compositor renders offscreen. Drive it with `control`,
  take pictures with `shot`. Costs no GPU.
- `headful`: gets its own virtual display (a vkms card), its own logind seat
  and, on first `tilo-vm input`, its own keyboard and pointer, so the real
  DRM and libinput paths run. The card is re-created after a VM reboot.
  `--outputs 2560x1600@2,1920x1080` gives it several monitors with their
  own modes and scales (`tilo-vm guide driving`).
  The hypervisor window does not show it; `shot` does, and `seat claim`
  moves the session onto seat0, which the window does show.

**Layer.** An immutable, content-addressed directory (`usr/...`) holding one
component's build, with `provenance.json` saying how it was built. The same
bytes are one layer, whoever built them.

**Generation.** A numbered snapshot of an account: which layer each component
uses, bottom first (later layers win). `swap` writes a new generation;
`rollback` switches back, `rollback --forward` or `--to <n>` forward again.
Generation 0 is the bare VM image.

**The `vm` account.** Components with VM-wide scope (`fs`, greeter, system
services) are swapped into the reserved account `vm`. Its layers merge into the
VM's own `/usr`, so they affect every account.

**Device and the `device` account.** A real machine that already runs a Tilo
dev image, such as a board, registered with `tilo-vm vm add` and reached over
SSH instead of a hypervisor, as root or as its owner's account through
`sudo -n`. An always-on board image runs its account's own session without a
greeter; the reserved account `device` is that session, so its layers reach the
board's real session and a swap restarts it. On a laptop the `device` account is
the owner's Tilo login through greetd on the built-in display: its layers
merge into the machine's `/usr` (with the `vm` account's) and a swap restarts
the owner's desktop in place, without logging them out (`tilo-vm guide
devices`).

**Seat.** `seat0` is the VM's real display, the one the hypervisor window
shows. It runs greetd until an account claims it (`tilo-vm seat claim`); the
claim is a lease that records who holds it.

**Authority.** Layers you build (in the VM or on the host) are
`authority = "local"`. They exist to test; they are never promoted to an
image. Layers taken from a published CI image (`--from ci:<tag>`) are
`authority = "ci"`.
