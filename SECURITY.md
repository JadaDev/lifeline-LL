# Security

LIFELINE gives the owner of a machine emergency access to it over one network port. Because the
receiver is designed to be internet-facing, the port's attack surface is deliberately small and is
the main thing this document describes.

## Threat model

The attacker is assumed to know the server's **IP and port** and to have **read all of this source
code**. They do **not** have the owner's LL password, and do not already have administrator/root on
the box. Security rests entirely on the password, never on hiding how the tool works.

## How the open port is protected

- **OPAQUE sign-in (aPAKE).** The password is never sent and is not stored on the server — only an
  OPAQUE verifier is, and it cannot be reversed into the password. The handshake also proves to the
  client that the server is genuine. See `crates/proto/src/auth.rs`.
- **No offline cracking.** OPAQUE limits an attacker to one password guess per live attempt; there is
  no material on the wire or on disk that enables an offline dictionary attack.
- **Online-guess rate limiting.** 8 wrong attempts lock an address out for 5 minutes, counting a whole
  IPv6 /64 as one address. See `crates/agent/src/guard.rs`.
- **Silent to scanners.** Anything that is not the exact protocol header receives zero bytes in reply.
- **Bounded input.** The pre-auth handshake is capped at 2 KB; encrypted records are capped and are
  allocated only as bytes actually arrive, so a forged length cannot exhaust memory. See
  `crates/proto/src/secure.rs`.
- **No slowloris / crowding.** A 15-second handshake deadline plus read timeouts close stalled
  connections; half-open connections are capped (256 total, 12 per /64).
- **Encrypted transport.** After sign-in, traffic is ChaCha20-Poly1305 with per-direction keys derived
  from the session and counter nonces; tampered, replayed or reordered data is rejected.
- **No phone-home.** The project contains no HTTP client, no telemetry, and no hardcoded URLs. The
  receiver only listens; the controller only connects to the address the user types. Nothing is sent to
  the author or any third party.

## Known limitations (be honest with yourself)

- **This code has not been independently audited.** The design is conservative, but no outside review
  has been done.
- **An attacker who already has administrator/root on the server can remove any program, including
  this one.** LIFELINE protects against lock-outs and mistakes, not against someone who already owns
  the box. Keep separate backups and your provider's console access.
- A determined connection flood from many addresses can cause churn in the half-open slots; the owner
  simply retries. The tool is thread-per-connection, sized for personal use, not mass hosting.
- Binaries are **not code-signed**; build from source if you want to verify what you run.

## Reporting a vulnerability

Please report privately using GitHub's **"Report a vulnerability"** (Security Advisories) on this
repository, rather than opening a public issue. Include steps to reproduce and the affected version.
