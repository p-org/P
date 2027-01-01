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

A `.pproj` file still works. It counts only in the current folder, and only if there is no `p.toml`. [`p migrate`](MIGRATING.md#project-files) turns it into a `p.toml`.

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

## Using another project

`[dependencies]` names the projects that this one uses, each with the path to its folder:

```toml
[project]
name = "app"

[dependencies]
common = { path = "../common" }    # from the folder of this file
```

Its names have the name of the project in front. This works in every place where a name can stand:

```text
machine Main {
    var timer: common.Timer;
    start state Init {
        entry { timer = new common.Timer(this); send timer, common.eStart, common.LIMIT; }
        on common.eTimeout do (t: common.tTimeout) { assert t.why == common.ELAPSED; }
    }
}
test tc { system { Main, common.Timer }; main Main; check common.Rising; }
```

An `import` at the top level gives the short names in its file, and only there:

```text
import common.{Timer, eStart, eTimeout};
```

- Each project has its own names. `app` can declare its own `Timer` and use `common.Timer` too. Only an import of a name that `app` also declares is an error.
- Nothing in `app` can be called `common`, not even a variable.
- Everything in `src/` and `spec/` of a project is visible to those that use it. `test/` is not. So nothing in `src/` and `spec/` may use a name that is declared in `test/` (`E0112`).
- Only the listed projects are visible, not the ones that they use themselves. If two of them use the same third project, it is there once.
- In traces, logs and reports the names of `app` are plain, and those of others are `common.Timer(2)`. Generated Rust and Lean code writes `common_Timer`.

What of the other project counts:

| In `common` | In a command on `app` |
|---|---|
| `invariant`, `axiom`, `init` | count: they say something about its machines and functions |
| `spec` | runs in the tests that name it: `check common.Rising`. `p observe` needs `--monitor common.Rising` or a test |
| `test`, `implementation`, `reachable`, proofs | do not count |
| errors | are shown |
| warnings | are not shown; `p check` in `common` shows them |
| `[check]` and other settings | do not count |
| mutations of `p check --mutation` | are only made in the code of `app` |
| states, handlers and statements for the coverage | are only counted in the code of `app` |
| Rust code in `foreign/` | is refused for now, unless `--ignore-foreign-files` leaves it out |

`p fmt` formats only the files of the project itself. The language server finds definitions and uses in both projects, but renames a name only from the project that declares it. If `app` uses that name, `app` then has errors to fix.

A mistake in `[dependencies]` is `P0002` if there is no project in the folder, and otherwise `P0007`:

- The name has to be the one in the `p.toml` of the other project.
- A path is written from the folder of the `p.toml`, not from `/`.
- Projects cannot use each other in a circle, and two different projects cannot have the same name.
- A folder of a project cannot contain another project that it uses.

## `std`: the library that comes with `p`

Every file can use `std`, in a project or not. It needs no line in `[dependencies]`:

```text
import std.{Timer, StartTimer, eTimeOut};

machine Client {
    var timer: Timer;
    start state Waiting {
        entry { timer = new Timer(this); StartTimer(timer); }
        on eTimeOut do { StartTimer(timer); }
    }
}
test tc { system { std.Timer }; main Client; }
```

It is ordinary P code, so everything in the last section also holds for it. A test has to list its machines in `system`, like those of any other project.

| File | What it has |
|---|---|
| [`Timer.p`](../../crates/p-driver/std/Timer.p) | `machine Timer(client: machine)`, `StartTimer(timer)`, `CancelTimer(timer)`, and `event eTimeOut: Timer`, which the client gets |
| [`FailureInjector.p`](../../crates/p-driver/std/FailureInjector.p) | `machine FailureInjector(nodes: set[machine], failures: int)`, which halts up to that many of the nodes, and `event eNodeFailed: machine`, which it announces just before |

What to know about the two machines:

- **A timer** runs out at some time after it is started. `p check` tries it at all times, also before messages that were sent long ago. One start gives at most one `eTimeOut`. After `CancelTimer`, an `eTimeOut` that is already on its way still arrives. With several timers, the payload says which one ran out: `on eTimeOut do (which: Timer) { .. }`.
- **The failure injector** can stop after any number of failures, also after none. A node that fails is halted: it needs no code for that, and messages to it are lost. Between `eNodeFailed` and the `halt`, the node can still do a few steps.

Other points:

- A program only gets the files of `std` whose names it uses. Reports and exports do not show the others.
- Places in it are shown as `<std>/Timer.p:17:21`. The language server writes these files into `~/.cache/p4/`, so that an editor can open a definition.
- Nothing in a program can be called `std`, and no project can have this name.
- Proofs cannot use the two machines and the two functions yet: they need actions, and functions that send (`V0101`). Generated Rust has no `choose`, which `FailureInjector` needs (`R0101`); `p export --rust --machine Client` leaves it out.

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
