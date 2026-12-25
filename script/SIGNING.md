# Signing a release

The app only accepts update information signed with one of the two keys built into it
(`crates/update/src/lib.rs`). The secret keys live in an account that no AI agent uses.
Shared folder: `/Users/Shared` on macOS, `C:\Users\Public` on Windows.

1. Push the tag `vX.Y.Z`, wait for the release workflow, write the English release text into the draft.
2. Normal account: `script/update-manifest.py prepare vX.Y.Z`
3. Signing account (macOS terminal):

   ```bash
   cp /Users/Shared/ftpcraft-update.json ~/
   cat ~/ftpcraft-update.json          # version, text and hashes as printed in step 2?
   ~/Tools/minisign -S -s ~/.minisign/ftpcraft.key -m ~/ftpcraft-update.json -t "FTPCraft X.Y.Z"
   mv ~/ftpcraft-update.json.minisig /Users/Shared/
   ```

   Compare the hashes with the ones GitHub shows next to the files of the draft.
4. Normal account: `script/update-manifest.py upload vX.Y.Z`
5. Check the draft (it now has `update.json` and `update.json.minisig`), then publish.

**Key lost or stolen:** sign with the replacement key, and release a version whose built-in keys no
longer contain the old one, with a new replacement key.
