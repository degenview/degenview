# Security policy

## Reporting a vulnerability

Please report it privately through GitHub's private vulnerability reporting (this repository's
Security tab, "Report a vulnerability"). Do not open a public issue for it.

## What counts

- Any script input that makes the engine panic, hang past its deadline or escape its memory /
  instruction limits.
- Any path by which script text reaches the file system, network, process launch, external
  code (`#import`/DLL/EX5), credentials, the user's broker accounts or the app's store.
- Any diagnostic or output that leaks host data not explicitly provided through the host trait.

## What the engine guarantees

- Scripts are interpreted with a bounded, deterministic runtime; scripts cannot open files,
  access the network, load native code, run processes, play sounds, show dialogs or trade.
- Refused features are named diagnostics, never silent no-ops.
- The crate has no ambient I/O, clock or network dependencies; all data comes through the host
  trait the application implements.

## How releases are protected

The crate is published to crates.io from a signed tag on `main` by its maintainer only when
approved; the application pins an exact version. Dependencies are checked for advisories,
yanked versions, licenses and sources on every pull request (`deny.toml`), and workflows are
audited with zizmor.
