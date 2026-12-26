# Security Policy

## Supported versions

| Version | Supported |
| --- | --- |
| 1.0.1 (latest release) | Yes |
| `main` development source | Yes, fixes land here first |
| 1.0.0 | No, update to 1.0.1 |

## Reporting a vulnerability

Please do not open a public issue for a security problem.

Use GitHub's private vulnerability reporting on this repository: open the **Security** tab and choose **Report a vulnerability**. If that option is not available, contact the maintainer through the GitHub profile https://github.com/byronwade and ask for a private way to send the report.

Please include:

- The version or commit you tested.
- The steps to reproduce the problem.
- What an attacker could do.
- Any suggested fix, if you have one.

You should receive an acknowledgement when the report is read. Please give the maintainer time to investigate and release a fix before disclosing the problem publicly.

## Scope notes

- LogicCut Studio runs a local MCP server and, in experimental crates, local network services for pairing cameras. Reports about access to these from other programs or devices are in scope.
- Never include real API keys, passwords, or private recordings in a report. Use placeholders.
