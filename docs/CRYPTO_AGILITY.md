# Crypto agility and post-quantum status

## Current backup formats

Portable encrypted JSON backups use the `workplan-secure-backup` format. Version 1 remains readable with PBKDF2-HMAC-SHA-256 (210,000 iterations) and AES-256-GCM. New exports use version 2, a distinct PBKDF2 key namespace (600,000 iterations), an explicit `pbkdf2-sha256-aes-256-gcm-v2` profile identifier, and authenticated additional data binding the format/profile. The reader rejects unknown versions/profiles, malformed salt/nonce sizes, unsupported KDF/cipher names, and iteration counts outside the supported range. This prevents an algorithm label from being silently reinterpreted; it is not post-quantum cryptography.

Native local database backups use versioned binary prefixes (`WPDB1`, `WPDB2`, `WPBP2`) and AES-GCM; portable `WPBP2` backups use PBKDF2. Any future algorithm change must use a distinct prefix/profile and preserve a read-only migration path for existing backups. Keep the legacy decrypt path covered by test fixtures and never silently rewrite an existing backup during read.

## Threat model

- Vault and backup contents are protected by symmetric encryption derived from a human password. A future quantum computer does not make AES-256 useless; Grover's generic search reduces the idealized key-search exponent, while weak human passwords and offline password guessing remain the dominant practical risk.
- Public-key post-quantum key establishment/signatures become relevant if teams need end-to-end key exchange, device identity signatures, or signed membership/invitation assertions. The current collaboration model authenticates members with Supabase Auth and enforces access server-side; it does not claim end-to-end encryption of shared task data.
- The Supabase Auth session, account recovery, server administrators, device compromise, memory while unlocked, and third-party AI providers remain outside the backup cipher's protection.

## Upgrade gate

Do not advertise post-quantum protection until a concrete requirement and threat model select a vetted KEM/signature, supported Rust/WebView/mobile implementations are verified, key rotation/recovery is designed, and cross-version restore/interoperability tests pass. A migration must never strand users whose only copy is an older backup. Keep the current symmetric format versioned and test legacy-read/new-write behavior independently.
