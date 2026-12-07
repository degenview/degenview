# Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

**Status:** DegenView is applying for SignPath Foundation's program. Until it is accepted, the Windows
releases are not signed.

## What is signed

The Windows executable (x64 and ARM64) and installers on the
[releases page](https://github.com/degenview/degenview/releases). Only files built from this
repository are signed. They are built by the release workflow on GitHub-hosted runners, from a signed
tag on `main`.

The macOS builds are signed and notarized with an Apple Developer ID, not by SignPath.

## Team

- Committers and reviewers: [nicoSWD](https://github.com/nicoSWD). Changes by anyone else arrive as
  pull requests and are reviewed before they are merged.
- Approvers: [nicoSWD](https://github.com/nicoSWD). Every signing request is approved by hand.

## Privacy

[Privacy policy](https://degenview.app/privacy-policy/), which covers the desktop app. To report a security problem, see [SECURITY.md](SECURITY.md).
