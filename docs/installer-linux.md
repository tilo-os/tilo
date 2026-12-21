# Tilo Installer for Linux

Keep the extracted folder together. Open a terminal in this folder and
run one of these commands as your usual user. Opening the installer leaves
your disks unchanged.

- `./tilo-imager` opens guided setup. Choose **As a desktop** to add Tilo
  as a sign-in option on a supported Linux system.
- `./tilo-imager --write-media` opens the drive writer. Use this if you
  already have a disk image or want to prepare a drive for another computer.

Check the [installation guide](https://tilo.so/docs/install/?mode=os)
for the exact model you’ll boot, even when you’re preparing the drive on
a different computer. If there’s no matching image, don’t substitute a
similar model. Its boot files may be different.

## Write a downloaded disk

1. In the guide for your model, use **Check your download** on the saved
   `.img.zst` file. Stop if the checksum doesn’t match. Development disks
   are unsigned and use a shared login without disk encryption. Use a spare
   drive, an isolated network and disposable data.
2. Drop the checked file into the drive writer. You can also open it
   directly from this folder with `./tilo-imager "/path/to/image.img.zst"`.
   The installer unpacks it in temporary storage. The size you see next is
   the space the disk image needs on the drive.
3. **Writing erases the selected drive.** Disconnect any other removable
   drives you don’t need. Match the drive’s name and capacity before you
   confirm. Wait for verification to finish before unplugging it.
4. Follow the startup instructions for your model. Keep your original
   boot drive or card so you can switch back.

If unpacking fails, check free space on this computer and verify the
download again. If writing stops partway through, write the whole disk
again before trying to boot it.
