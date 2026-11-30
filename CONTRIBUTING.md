# Contributing

Thanks for taking a look. This is a hobby project, but small, focused
contributions are welcome.

## Before opening a PR

- Run `cd daemon && cargo fmt && cargo test`.
- If you change firmware, build it with ESP-IDF 5.5.x:
  `cd firmware && idf.py build`.
- Keep secrets out: no `firmware/main/secrets.h`, PSKs, Spotify tokens, Wi-Fi
  credentials, private audio, or personal device IDs.
- Update the relevant docs (`README.md`, `docs/`, or the ADRs) when behavior
  changes.
- Do not add model binaries or large datasets unless they are required to build
  and are appropriately licensed. `firmware/main/models/wake_model.tflite` is
  the small wake model used by the firmware.

## Style

- Rust: `rustfmt` defaults; keep the parser deterministic and local.
- Firmware: C11/C++17, ESP-IDF style, no dynamic allocation in audio paths.
- Logs: never log PSKs, tokens, or raw audio paths from private corpora.

## Reporting bugs

Include the commit, host/firmware versions, and the smallest relevant log
excerpt. Redact device IDs, Wi-Fi names, IP addresses, and transcripts if they
are personal.
