# LIFELINE — JadaDev LL Controller & LL Receiver

Emergency, owner-only access to your own Windows and Linux servers — so you can always get
back in when Remote Desktop is stopped, its port is blocked, or the Windows password is changed,
lost, or taken by something that broke into the box.

Made by **JadaDev** (**JADOVEX**).

![LL Controller screenshot](Screenshot.png)

> **In one line:** you run a small agent (the *Receiver*) on your server; from your own computer
> you open the *Controller*, type the server's IP and one password that only you know, and you're
> in — even at the Windows sign-in screen. The connection is **direct and end-to-end encrypted**.
> Nothing is sent to JadaDev, to Anthropic/Claude (Yes We Chillin with Claude Code) It's making Miracles, or to anyone else. There is **no backdoor**.

---

## 1. What's in the box

| Program | Runs on | What it is |
|---|---|---|
| **LL Controller** (`LL_Controller.exe`) | **Your** computer | The app you drive. Type an IP + your LL password to connect. |
| **LL Receiver** (`LL_RDP.exe`) | Each **Windows** server | A tiny system service that is always on, from boot, before anyone signs in. |
| **LL Receiver** (`LL_RDP_linux`) | Each **Linux** server | The same, as a systemd service. |

The two programs talk **directly** to each other over one TCP port (default **47600**). There is
no middle server, no cloud, no account to create. If your two machines can reach each other, it works.

---

## 2. Set it up (once per server)

Do this **while you still have normal access**, so the way back in is ready before you ever need it.

### Windows
1. Copy `LL_RDP.exe` to the server and run it. Accept the administrator prompt.
2. The setup window opens. Choose or **Generate** an **LL password**, pick a **Port** (default 47600),
   and press **Install / Upgrade**.
3. If your hosting provider has its own firewall / security group, allow **TCP 47600** (or your port) there too.

   *Command-line alternative:* `LL_RDP.exe install` (interactive), or
   `LL_RDP.exe install --port 47600 --password-stdin`.

### Linux
```sh
chmod +x LL_RDP_linux
sudo ./LL_RDP_linux install
```

### Then, from LL Controller
Type the server's address and your LL password, e.g. `203.0.113.10:47600` (or just the IP if you kept
the default port), and connect — **once, now**, to confirm it works before you rely on it.

---

## 3. How you use it, and exactly what happens

Open **LL Controller**, enter `IP:port` and your **LL password**, press **Connect**.

- Your computer opens a direct TCP connection to the server and runs the sign-in handshake (section 5).
- On success you land on the **Overview**. Across the top are the tabs:

| Tab | What it does | What actually happens on the server |
|---|---|---|
| **Overview** | Health of the machine + a one-click **Repair Remote Desktop / SSH**. | Reads CPU/RAM/disk; Repair re-enables RDP/SSH, opens the firewall **for the port already configured**, and starts the service. |
| **Remote control** | See and control the screen, **including the Windows sign-in screen**. | A helper running as SYSTEM captures the screen and replays your mouse/keyboard. |
| ↳ **Sign in** | Set a new account password (old one not needed), type it into the sign-in box, and fix RDP — one click. | Resets the chosen account's password, saves it in your panel, types it on screen. |
| ↳ **Saved text** | Save texts (like the Windows password) and type them on screen with one click. | Types the text where your cursor is. Stored encrypted on **your** computer only. |
| **Files** | Browse, download, upload, zip, and edit text/code files. | Reads/writes files with the server's full rights; saving keeps a file's owner and permissions. |
| **Terminal** | A full shell (PowerShell/CMD on Windows, your shell on Linux). | A real console session with the service's rights. |
| **Accounts** | Reset any password without the old one; unlock/enable/disable; create an admin. | Uses the OS's own account APIs. |
| **Services / Processes / Activity** | Start/stop/restart services, end processes, read the log of everything done. | Standard OS calls; refuses the dangerous ones (section 6). |
| **Power** | Restart / shut down. | OS shutdown. |

### Repairing a locked-out server, exactly
1. Connect with LL Controller (this path does **not** depend on RDP, SSH, or any Windows password).
2. **Overview → Repair** turns Remote Desktop back on, opens the firewall for your RDP port, and starts the service.
   It **never changes your RDP port**, and it **won't restart RDP while someone is connected** through it.
3. If you forgot the Windows password: **Remote control → Sign in**, pick the admin account, set a new password,
   and it signs you in.

### Removing it
- **Windows:** the setup window's **Uninstall** button, `LL_RDP.exe uninstall` (as admin), or
  **Settings → Apps → JadaDev LL Receiver**.
- **Linux:** `sudo ll-rdp uninstall`.
- Uninstall removes **only** the receiver's own service, scheduled task, firewall rule, and folder.
  **Your Remote Desktop settings, accounts, firewall rules, and files are left exactly as they are.**

---

## 4. How it works (under the hood)

- The **Receiver** is installed as a system service:
  - **Windows:** a LocalSystem service `LL_RDP` set to auto-start, plus a once-a-minute scheduled task
    (*JadaDev LL Receiver Watchdog*) that starts it again if something stops or disables it.
  - **Linux:** a systemd unit `ll-rdp` with `Restart=always`.
  - Because it is a service, it is running **before anyone signs in**, which is why you can reach the
    sign-in screen itself.
- The Receiver **only listens** on its one port. It makes **no outbound connections** (its only local
  checks are to `127.0.0.1` to see whether a port is answering).
- The **Controller** connects **only to the IP and port you type**. Each feature (control messages,
  terminal, screen, file transfer) uses its own separate, separately-authenticated connection.
- Settings on the server live in an **ACL-locked folder** (`C:\Program Files\JadaDev LL Receiver\data`
  on Windows, `/etc/ll-rdp` on Linux) readable only by SYSTEM/administrators (root).

---

## 5. How it is secured

**Sign-in uses OPAQUE** (an aPAKE — asymmetric password-authenticated key exchange, Ristretto255 +
Argon2). In plain terms:

- **Your password is never sent** — not in the clear, not hashed, not encrypted. OPAQUE proves you know
  it without the password (or anything derived from it) ever leaving your computer.
- **The server never stores your password.** It holds only an OPAQUE *verifier*. Someone who steals that
  file still cannot sign in with it, and cannot read your password from it.
- **Mutual proof.** The handshake also proves to *you* that the box you reached is the real server that
  holds your password — not an impostor who grabbed your IP.
- **Everything after sign-in is encrypted** with ChaCha20-Poly1305, using keys derived *live* from that
  one session (HKDF-SHA256), a different key each direction, with counting nonces. Tampered, replayed, or
  reordered data is rejected.

**Finding the IP and port is not enough:**

- A **port scanner gets nothing back** — the receiver sends zero bytes to anything that doesn't speak its
  protocol and prove the password. A wrong password reveals **no** hostname, OS, or any detail.
- **Guessing is throttled:** 8 wrong attempts **lock that address out for 5 minutes** (by IPv6 /64 block),
  and there are caps on half-open connections so nobody can flood it.
- The handshake has a **15-second deadline**.

**One credential, no master key:**

- There is exactly **one** way in: **your LL password**. There is **no second password, no recovery
  account, no vendor key, no cloud login**. The password can only be changed **on the machine itself**
  (the setup window, or `LL_RDP.exe set-password` / `sudo ll-rdp set-password`) — never remotely.
- On **your** computer, remembered LL passwords, saved account passwords, and saved texts are encrypted
  with **Windows DPAPI**, tied to your Windows user — so the stored file is useless on another computer
  or to another user.

---

## 6. What it refuses to do (so it can't break your server)

- It **won't take** the RDP/SSH port or core Windows ports for itself, and won't use a port already in use.
- **Repair never changes your RDP port** and never restarts RDP while someone is connected.
- It **won't stop services** the machine needs to boot, reach the network, or sign anyone in.
- It **won't end** vital system processes.
- It **won't disable the last administrator** who can still sign in.
- It **won't delete or move** system folders (Windows, System32, /etc, /usr, …). *(The terminal, like any
  real shell, has no such limits — that's on you.)*
- Uploads **leave free disk space** so a transfer can't fill the system drive.
- Saving an edited file **keeps its owner and permissions** (so you don't break, say, a web server's config).

---

## 7. Is there a backdoor? No. Here's the proof, not just the promise.

**This tool does not send your data to JadaDev, to Anthropic/Claude, or to anyone.** It is a direct,
end-to-end connection between *your* computer and *your* server. There is no analytics, no "phone home",
no hidden account, no telemetry, no update server.

You do not have to take that on faith — the whole thing is small and readable, and you can check these
facts yourself:

| Claim | How to check it (run in the source folder) |
|---|---|
| No HTTP/network libraries are even included | `findstr /s /i "reqwest hyper tokio ureq curl" crates\*\Cargo.toml app\src-tauri\Cargo.toml` → nothing |
| No web addresses anywhere in the code | search the `crates\` and `app\src` folders for `http://` / `https://` → nothing (only a config schema reference) |
| The UI sends nothing to the web | search `app\src` for `fetch(`, `sendBeacon`, `analytics`, `googleapis`, `new WebSocket` → nothing (the only `navigator.*` is clipboard copy) |
| The agent never dials out | the only network calls in `crates\agent\src` are *listen* (`bind`) and *localhost* `127.0.0.1` self-checks — no connection to any outside address |
| No personal/contact data is embedded | search the source for any email address or author contact → nothing |

The only two network conversations that ever happen are:

1. **Controller → the server IP you typed** (encrypted, authenticated with your password), and
2. the server **listening** for exactly that.

That's it. No third party is ever contacted. "End to end" here is literal: there is **no middle server at
all** to pass through.

### The honest limits
- **This is not externally audited.** The design above is strong, but no one outside has formally reviewed it.
- **Anyone who already has administrator/root on the server can remove any program — including this one.**
  LIFELINE protects you against lockouts and mistakes, not against an attacker who already owns the box and
  sets out to rip it out. **Keep your own backups and your provider's console access.**
- **It can't help** when the machine is off, won't boot, or has no network — use your provider's console then.
- **Resetting a Windows password** makes files that account encrypted with EFS, and passwords it saved in a
  browser, unreadable. Windows does this on *every* forced reset, not just this tool.
- The programs are **not code-signed**, so Windows SmartScreen or antivirus may warn the first time. You can
  rebuild them yourself (below) to be sure the binary matches the source.

---

## 8. Build it yourself

From the project root (needs Rust with the Visual Studio C++ tools, Node.js, and once
`rustup target add x86_64-unknown-linux-musl`):

```powershell
.\build.ps1
```

It produces `JadaDev LL Controller\LL_Controller.exe`, `JadaDev LL Receiver\LL_RDP.exe`, and
`JadaDev LL Receiver\LL_RDP_linux`. Run the tests with `cargo test --workspace` and, in `app\src-tauri`,
`cargo test`; check the UI types with `npx tsc --noEmit` in `app`.

---

*LIFELINE — made by JadaDev (JADOVEX). Your servers, your password, your connection.*
