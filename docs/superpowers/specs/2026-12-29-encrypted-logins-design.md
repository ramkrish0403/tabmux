# Encrypted browser logins

Approved by the owner on 2026-12-29. For Linux and macOS.

## Why

Until now WebKit wrote the cookies of browser tabs to disk as plain text. Whoever gets a copy of the home
folder, a backup or the disk could use the logins in them. That should end before tabmux gets more users.

## What changes for the user

- Nothing to set up, and nothing new on the screen as long as it works.
- On Linux existing logins are taken over at the first start. On macOS only WebKit can read its old file, so
  sites ask to sign in once more. The plain files are deleted on both.
- If the system's keyring is locked, the system asks for its password when the first page opens. Until
  then, or if that is refused, the tab says so instead of opening the page signed out.
- Without a keyring everything stays as it was, and the profile menu says that logins are not encrypted.
- Pages may load a little slower after a restart, because nothing they load is kept on disk any more.

## How it works

- One random key for all profiles, in the system's keyring: the Secret Service on Linux (GNOME Keyring,
  KWallet), Keychain on macOS.
- WebKit keeps cookies only in memory. tabmux hears about every change and writes all cookies that outlive
  a restart to `<data dir>/browser/logins/<profile ID>`, encrypted (XChaCha20-Poly1305, with the profile ID
  bound to it, so files cannot be swapped).
- Before the first page of a profile loads, its cookies are back in WebKit. On Linux the page waits for that.
  On macOS all profiles are filled before any page may open.
- If WebKit's network process crashes, the cookies in memory are gone. A cookie of tabmux's own, which no site
  gets, shows that. The known cookies are then put back after the next page has loaded.
- WebKit's cache on disk is off, because it stores `Set-Cookie` headers as well. There is no setting for it,
  so an empty file takes the place of its folder. On macOS the folder for cookies is replaced the same way,
  which needs no undocumented calls.
- On macOS the key is read and written with Apple's `security` tool. tabmux is not signed by a registered
  developer, so Keychain would ask again after every update if tabmux read the key itself.
- A file that cannot be read, because the key is gone or the file is damaged, is set aside, not deleted.

## What it does not protect against

- Programs that run as the user while the keyring is open. They can ask it for the key, as with Chrome.
- What sites keep outside cookies (local storage, IndexedDB). It stays readable.

## Approaches considered

1. **Only cookies, key in the keyring** (chosen). What Chrome does. No new software needed.
2. **An encrypted folder for everything WebKit stores.** Protects more, but needs `gocryptfs` on Linux and
   an encrypted disk image on macOS, both mounted while tabmux runs.
3. **A password of tabmux's own.** One more question at every start, for no more protection.
