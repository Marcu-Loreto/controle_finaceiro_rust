---
name: Casa em Dia environment lessons
description: Non-obvious environment constraints for the Rust household budget app
---
- Nix `whisper-cpp` 1.7.5 segfaults (no CPU backend). Build static from source (`artifacts/web/scripts/setup-whisper.sh`).
- App schema is owned by SQLx migrations; `db push` was removed from the post-merge script.
  **Why:** a Drizzle push of the empty `lib/db` schema against the same database would target app tables.
- The preview is a cross-site iframe: cookies need SameSite=None; Secure; Partitioned in dev.
- In a nix-shell build, whisper.cpp silently disables AVX (SOURCE_DATE_EPOCH); a Docker build enables it unless every GGML_AVX/FMA/F16C/BMI2 flag is OFF. Verify CPU claims under Docker conditions.
