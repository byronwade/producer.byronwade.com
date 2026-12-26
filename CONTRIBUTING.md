# Contributing to LogicCut Studio

Thank you for considering a contribution. LogicCut Studio is open source under the GNU General Public License v2.0.

## Before you start

- Read the [README](README.md) for what the published 1.0.1 release does, what is newer on `main`, and which crates are experimental.
- For a large change, open an issue first so the approach can be discussed.
- By contributing, you agree that your contribution is licensed under the same license as the project, GPL-2.0.

## Development setup

The app is built on Windows x64. You need:

- Rust (the repository builds with Rust 1.91.1, `x86_64-pc-windows-msvc`)
- Visual Studio Build Tools with the Windows SDK
- LLVM with `clang` on the path, for the OBS headers
- Python 3.12 or later, and Git

Check the workspace:

```powershell
cargo check --workspace --tests
```

The experimental standalone crates are not members of the root workspace. Test one on its own:

```powershell
cargo test --manifest-path crates/media-assemble/Cargo.toml --locked
```

## Making a change

1. Fork the repository and create a branch from `main`.
2. Keep the change focused, and keep names grouped by feature.
3. Add or update tests for behavior you change.
4. Run the checks above before opening a pull request.
5. Describe what changed, how you tested it, and what you did not test. Say plainly when something was only tried with stand-in services, fixtures, or simulated devices.

## What not to include

- API keys, tokens, passwords, certificates, or `.env` files.
- Personal paths, account names, private server addresses, or private recordings.
- Large media files or build output.
- Code under a license that cannot be combined with GPL-2.0, including AGPL code.

## Conduct

Participation is covered by the [Code of Conduct](CODE_OF_CONDUCT.md).
