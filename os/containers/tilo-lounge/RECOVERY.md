# Recovering a Lounge after an upgrade stops

If the server reports **earlier workspace server state**, keep the previous
version running if it is still up. The newer server would look elsewhere for
its records. It could show the same workspace name and ID with an empty file
list and refuse the original owners. The old records may still be intact.

## Check before switching versions

From the new checkout, point this read-only check at the **server volume**.
For a local stack this is the `server` directory inside `TILO_SH_STATE`.

```sh
sh os/containers/tilo-lounge/entrypoint.sh --check-volume "$TILO_WORKSPACES_STATE"
```

The check exits with status 2 if it finds an earlier server directory,
workspace records missing their device identity or an unreadable volume.
Verify the path and the mounted volume first.
An absent path also passes because a first deployment can create it. Passing
this check alone does not verify your backup or convert any records.

For a local stack, check the `home` volume too. Every stack restart prepares
shared secrets. If the Lounge already has records, the stack also checks for
the saved workspace ID, matching record and owner root before it starts.
If any are missing, restore them together from a consistent backup.

## Preserve the complete state

1. If an upgrade already opened an empty workspace, stop accepting writes to
   it. Keep both histories, including any changes made after the switch.
2. Arrange a consistent backup. Stop all writers together, including the API,
   or use a coordinated snapshot. Include the complete server and API volumes,
   the original deployment configuration, owner root, device identity and
   any separate people keys and secret stores. Keep the old version available.
3. Protect the backup as you would the original. Preserve ownership, permissions,
   extended attributes and links. Verify the copied files against the stopped
   originals and keep an untouched copy offline. Never paste keys into logs or
   support messages.

Do not run `up --fresh` or `down --wipe`, issue new owner credentials, or move
files into the new store to get past a refusal. A workspace ID names the
workspace. It cannot restore membership, signatures or decryption keys.

## Verify recovery on a separate copy

Use the matching previous server **and API**, with the previous configuration,
on a private copy disconnected from production peers and external services.
Keep the original paths inside that environment. Start with the pre-upgrade
backup when available. If both layouts exist, preserve them together.

Have returning members use their existing identities. Check the workspace ID,
owners, roles and agent list, then compare messages, linked tasks, file
contents, each person's mail and vault access, and the desktop layout with
the earlier inventory. Check that private records are still private. Restart
the copy and repeat the checks. If anything is missing or a login fails, stop
and preserve that copy for diagnosis.

The earlier image kept records under `<name>/server/server/` or an earlier
`relay` directory. The current daemon keeps them under its own `state/` tree.
Both can coexist on one volume. Opening the earlier history recovers that
view only. Keep the previous version until a conversion for your exact
formats has verified the original signatures and any later edits, and both
owners can reopen their data after a restart.
