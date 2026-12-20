# Tilo Installer for Windows

Open **Tilo Installer** from Start, or run the portable EXE. The first
screen lets you choose which computer will run Tilo. Opening the installer
doesn't change any partitions.

- **On this computer** checks this PC and the available release. If setup
  says it can't install here, stop there. Direct installation requires a
  compatible release for this PC. Keep Windows and its recovery tools intact.
- **Make a USB installer** lets you identify the computer that will boot
  from the drive. Choose that computer's model even if you're preparing the
  drive on a different PC.
- **I already have an image file** takes you to the drive writer. If you
  installed the setup EXE, you can also right-click an .img.zst file in
  Explorer and choose **Review with Tilo Installer**. On Windows 11, look
  under **Show more options**.

If you see **Unfinished Tilo installer** and there’s no compatible release,
choose **Back** to keep the installer for later. To reclaim the space,
choose **Remove Tilo installer** and wait for setup to confirm removal.
You don’t need another download for this.

Check your download in the [installation guide](https://tilo.so/docs/install/?mode=os)
before writing a development image. Use only a spare drive. Check the
model and capacity and disconnect other removable drives you don't need.
Writing erases the selected drive. Wait for verification before unplugging
it. If you cancel during writing, write the image again before using it.

The installer can open an .img.zst file directly. It needs temporary
storage for the expanded disk. Opening the archive doesn't start a write.
