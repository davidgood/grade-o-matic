# Security Policy

## Supported versions

Grade-O-Matic is under active development. Use the latest commit on `main` as the reference for security reports. If you found an issue in an older revision, include its commit SHA and say whether the current branch is affected, if known.

## Reporting a vulnerability

Use [GitHub’s private vulnerability reporting form](https://github.com/davidgood/grade-o-matic/security/advisories/new) if the repository offers it. If the form is unavailable, [open a GitHub issue](https://github.com/davidgood/grade-o-matic/issues/new) asking for a private contact method and keep the description generic.

In the private report, include the affected revision and component, the account role or access needed, and the observed or expected impact. Use an environment you control and redact credentials, tokens, and real student information. Keep vulnerability details out of public issues and pull requests while disclosure is being coordinated.

## Scope

This policy covers the repository’s web UI, API, and deployment configuration. Grade-O-Matic handles accounts, class rosters, assignments, submissions, attachments, and grading data. Treat requests and uploaded files as untrusted, including those from signed-in accounts.

- Server-side authorization must enforce role, class ownership or enrollment, and resource-level permissions before reading or changing protected data.
- Students must only access submissions and grading information they are authorized to see. Instructors must only manage classes and student records within their authorized scope.
- Authentication must protect session tokens and credentials. Cookie-authenticated writes must enforce CSRF protection.
- Private files must remain accessible only to authorized users.

Report failures of these controls and other issues with a concrete impact on confidentiality, integrity, or availability. Include which users or records could be affected.
