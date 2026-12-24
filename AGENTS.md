# Project: Android Auto Receiver SDK

A portable head-unit SDK for Android Auto, written in Rust. Not an IVI application.

- Hobby project, unofficial and uncertified. License: GPL-3.0-or-later.
- Wired AOA first; validate on Linux x86_64 and Raspberry Pi 4B.
- Read `docs/requirements.md` and `docs/architecture.md` only when a task needs them.
- Run `sh scripts/ci.sh` before reporting work as complete.

## Never

- Invent protocol details, bypass authentication or embed credentials.
- Commit or ship certificates or private keys; the integrator supplies them at run time.
- Copy code comments or documents from other open-source projects (license-required text excepted).

Detailed rules are in `.claude/rules/`, which is local and not in the repository.
