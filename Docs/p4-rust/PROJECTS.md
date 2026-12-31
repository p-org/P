# Projects

A P project is a folder with a file `p.toml`:

```text
lock/
  p.toml     the name of the project, and settings
  src/       the machines
  spec/      what has to hold
  test/      the tests, and the machines that set them up
  foreign/   Rust code for `fun f(..): ..;` without a body
```

`p new lock` creates one with a small model that passes `p check`.

All `.p` files in `src/`, `spec/` and `test/`, and in the folders below them, belong to the project. Nobody has to list them. None of the folders has to exist. A `.p` file next to `p.toml` does not belong to the project, and `p compile` and `p check` warn about it (`P0006`).

## Which project a command works on

Every command takes the project in the same way:

```bash
p check                    # the project of the current folder, or of the nearest folder above it
p check lock               # the project in the folder `lock`
p check lock/p.toml        # the same
p check a.p b.p            # only these files, without a project
```

This also holds for `compile`, `export`, `verify` and `observe`. `p fmt` without files formats those of the project. The language server uses the nearest project that has the open file.

A `.pproj` file still works. It counts only in the current folder, and only if there is no `p.toml`.

## Settings of `p check`

```toml
[project]
name = "lock"

[check]                    # for every `p check` in this project
schedules = 1000
invariants = true

[check.ci]                 # added by `p check --profile ci`
schedules = 100_000
max-steps = [5000, 50000]  # for unfair and for fair schedules
```

- A setting is an option of `p check` with its long name: `schedules = 1000` is `--schedules 1000`, `invariants = true` is `--invariants`, and `shrink = false` is `--no-shrink`.
- The profile wins over `[check]`, and the command line wins over both. `--no-invariants` switches off what the file switches on.
- A wrong name or value is an error with its place in the file.
- The line `Replay:` in a report has the options that the replay needs in this project.

These options can be settings: `default-buffer`, `dpor`, `exact-state`, `invariants`, `jobs`, `liveness`, `liveness-threshold`, `max-depth`, `max-queue-size`, `max-states`, `max-steps`, `mode`, `scalarset`, `schedules`, `seed`, `shrink`, `strategy`, `strict-lints`, `symmetry`, `timeout`.

The name of a project has letters, digits and `_`, does not start with a digit, and is no word that P reserves.

## Several projects in one repository

A `p.toml` at the top lists their folders. A `*` stands for any one folder:

```toml
[workspace]
projects = ["common", "tutorial/*"]
```

`p check --all` checks each of them with its own settings, and ends with one line for all:

```text
Projects: 3 passed, 1 failed (raft)
```

- The file with the list can be in the current folder or above it, and it can be a project itself.
- All `p.toml` files are read before the first check starts. With `--profile ci`, every project needs a `[check.ci]`, which can be empty.
- The exit code is 1 if some project failed, 3 if none failed but some check was inconclusive, and 0 if all passed. Settings that do not fit the tests of a project count as failed.
- In `--json` and `--ndjson`, each report has the name of its project in `project`.
- Projects with Rust code are not run this way; `--all` reports them as failed. Check them one by one with `--allow-foreign`.
