# Files, environment, instructions, skills, and MCP

Spacesuit gives Codex the project image, workspace, and only the host inputs
selected in `.devcontainer/spacesuit.yaml`. An instruction cannot grant a host
file, credential, route, device, privilege, or engine that the project did not
configure.

## Development tools

Install stable operating-system packages and large toolchains in
`.devcontainer/Dockerfile`. Use the repository's normal package manifests and
lockfiles for dependencies that change with the source tree. Codex runs all
checks inside the project container; a same-named host executable is never a
fallback.

Installing a container client does not grant a host or private engine.
Installing a cloud or Kubernetes client does not grant identity, kubeconfig,
or network access. Those are separate project settings.

## Personal Codex instructions

`agents.codex.personal_instructions` defaults to true. At launch or reconnect,
Spacesuit reads personal guidance from the requesting user's local
`CODEX_HOME` (normally `~/.codex`). It checks only `AGENTS.override.md` and
`AGENTS.md`. Without project injection, it copies the available files verbatim.
Set this option to false to skip personal files while keeping project context.

## Project instructions

Repository files already under `/workspace` follow the official Codex
instruction-discovery rules. `spacesuit_context.injection.files` adds ordered
context from selected project-relative regular files. Add this fragment to a
project file with `schema_version: "1"`:

```yaml
spacesuit_context:
  injection:
    enabled: true
    files:
      - .devcontainer/SPACESUIT_PROJECT.md
```

List each file once. Spacesuit writes the full text to `$CODEX_HOME/AGENTS.md`
inside the environment. Personal guidance comes first when enabled. A nonblank
personal `AGENTS.override.md` takes precedence over the personal `AGENTS.md`.
The listed files follow in order, separated by blank lines. Codex reads this
guide at startup and discovers repository instructions separately. You can
edit, commit, and merge the repository's `AGENTS.md` normally.

Reconnect and start a new Codex session to pick up changes. Spacesuit keeps
its copies private (mode `0600`). It reports conflicts and preserves files it
doesn't own or that have been edited inside the environment.

When upgrading an existing project, refresh its registration locally to
capture the guide. Use an updated base image for retained workspaces. Spacesuit
removes verified references and restores Git tracking while keeping authored
text. If ownership is unclear, cleanup stops for review.

## Skills

Skills can come from project folders, explicit host overlays, or an exact Git
ref:

```yaml
skills:
  project_folders: [.skills]
  host_overlay_folders: [~/.codex/skills]
  sources:
    - url: https://github.com/example/team-skills.git
      ref: tag:v1.2.3
      collections: [rust]
      include: [rust/**]
      authentication_host: github.com
```

Git sources resolve to one exact commit before publication. Host overlays and
Git authentication are explicit; imported content cannot choose another host
path, credential, target, or network route. Skill scripts execute with the
ordinary authority of the project container.

A conventional project layout remains simple:

```text
/workspace/
  AGENTS.md
  .codex/
    skills/
      review/
        SKILL.md
        references/
        scripts/
```

## Environment values, files, and mounts

- `environment.values`, `environment.json`, `environment.include`, and
  `environment.contents` produce explicit environment variables.
- `seed.files` copies bounded inputs; `seed.generate` creates declared
  non-secret content.
- `mounts.read_only` and `mounts.read_write` grant distinct live host-path
  access.

Secret references are resolved only for their declared consumer and never
written back to project configuration, plans, logs, or diagnostics. Missing,
overlapping, unstable, or unsafe sources fail closed.

## MCP servers

Configure upstream Codex MCP settings under `agents.codex.configuration`. A local MCP
server must already exist in the project image. An external server also needs
its exact egress and credential configuration; a host-local server needs an
explicit host-service route. Spacesuit does not import ambient host MCP
servers or expose a general localhost bridge.

## Diagnose a missing input

Use `spacesuit status --format json` for current environment state and
`spacesuit policy` for requested, effective, realized, and verified authority.
`spacesuit logs` reports bounded lifecycle events without copying host content
as a fallback.

See [custom environments](custom-environment.md),
[authentication, secrets, and Git](auth-and-git.md), and
[capabilities and authority](../concepts/capabilities-and-authority.md).
