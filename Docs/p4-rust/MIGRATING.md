# Moving a model from P 3 to P 4

P 4 is a new language, and it writes several things in another way than P 3. `p migrate` rewrites a model:

```bash
p migrate                    # the project of the current folder
p migrate Lock.pproj         # a project of P 3, with all projects that it includes
p migrate A.pproj B.pproj    # two projects that include the same one
p migrate a.p b.p            # only these files
p migrate --check            # changes nothing; exits with 1 if a file would change
```

The model has to compile first, with the rules of P 4. If `p compile` reports errors, correct those before anything else.

Commit your files before, as `p migrate` writes over them. It keeps the comments and the layout; run `p fmt` afterwards if you want its layout. A second run changes nothing more. Projects in `[dependencies]` stay as they are: migrate each of them on its own.

If several projects include the same `.pproj`, name them all in one command. The included project changes too, and a project that still has the old forms does not fit to it any more.

**The model does the same as before.** Before it writes anything, `p migrate` compiles the result. In our tests, `p check` gives the same verdicts, bugs and numbers of states for each of the models in this repository, before and after.

At the moment `p` still accepts the forms of P 3, so you can migrate one project after the other. A later version removes them.

## An example

This model

```p
type tRequest = (client: machine, id: int);
event eRequest: tRequest;
event eAccepted: int;

param nClients: int;

machine Server {
  var log: seq[int];
  var seen: map[int, bool];

  start state Serving {
    on eRequest do (r: tRequest) {
      var other: int;
      if (!(r.id in keys(seen))) {
        log += (sizeof(log), r.id);  // new
        seen[r.id] = true;
      }
      foreach (other in log) {
        print format("{0} is done", other);
      }
      send r.client, eAccepted, r.id;
    }
  }
}

machine Client {
  var server: Server;
  start state Init {
    entry (setup: (server: Server, n: int)) {
      var i: int;
      server = setup.server;
      while (i < setup.n) {
        send server, eRequest, (client = this, id = i);
        i = i + 1;
      }
    }
    on eAccepted do (id: int) { }
  }
}

machine Main {
  start state Init {
    entry {
      new Client((server = new Server(), n = nClients));
    }
  }
}

spec NoneTwice observes eAccepted {
  var done: set[int];
  start state S {
    on eAccepted do (id: int) {
      assert !(id in done), format("{0} is accepted twice", id);
      done += (id);
    }
  }
}

module System = { Server, Client, Main };

test param (nClients in [1, 2]) tcAccepted [main=Main]:
  assert NoneTwice in System;
```

becomes

```p
type tRequest = (client: machine, id: int);
event eRequest: tRequest;
event eAccepted: int;

const nClients: int;

machine Server [buffer = queue] {
  var log: seq[int];
  var seen: map[int, bool];

  start state Serving {
    on eRequest do (r: tRequest) {
      if (!(r.id in seen)) {
        log.append(r.id);  // new
        seen[r.id] = true;
      }
      for (other in log) {
        print f"{other} is done";
      }
      send r.client, eAccepted, r.id;
    }
  }
}

machine Client(server: Server, n: int) [buffer = queue] {
  start state Init {
    entry {
      var i: int;
      while (i < n) {
        send server, eRequest, (client = this, id = i);
        i = i + 1;
      }
    }
    on eAccepted do (id: int) { }
  }
}

machine Main {
  start state Init {
    entry {
      new Client(server = new Server(), n = nClients);
    }
  }
}

spec NoneTwice observes eAccepted {
  var done: set[int];
  start state S {
    on eAccepted do (id: int) {
      assert !(id in done), f"{id} is accepted twice";
      done.add(id);
    }
  }
}

module System = { Server, Client, Main };

test tcAccepted(nClients_value: int in [1, 2]) {
  system System;
  main Main;
  check NoneTwice;
  define nClients = nClients_value;
}
```

## What changes

| P 3 | P 4 |
|---|---|
| `s += (i, x)` on a sequence | `s.insert(i, x)`, or `s.append(x)` if `i` is `sizeof(s)` |
| `s -= (i)` | `s.removeAt(i)` |
| `u += (x)`, `u -= (x)` on a set | `u.add(x)`, `u.remove(x)` |
| `m += (k, v)`, `m -= (k)` on a map | `m.insertNew(k, v)`, `m.remove(k)` |
| `sizeof(s)`, `values(m)` | `s.size()`, `m.values()` |
| `k in keys(m)` | `k in m` |
| `format("{0} of {1}", a, b)` | `f"{a} of {b}"` |
| `foreach (x in s)` with `var x` further up | `for (x in s)` |
| `case eStop: { }` in a `receive` | `case eStop { }` |
| `on null do` | `on idle do` |
| `entry (x: (s: Server, n: int))` in a start state, and `new M((s = a, n = 2))` | `machine M(s: Server, n: int)`, and `new M(s = a, n = 2)` |
| `event e: (int);` and `(3,)` | `event e: int;` and `3` |
| `send m, e, a, b;` | `send m, e, (a, b);` |
| `test t [main=M]: assert S in A;` | `test t { system A; main M; check S; }` |
| `param n: int;` and `test param (n in [1, 2]) t [main=M]: A;` | `const n: int;` and `test t(n_value: int in [1, 2]) { .. define n = n_value; }` |
| `assume e` and `(pairwise)` in a test | `where e` and `cover 2` |
| `module A = assert S in B;` | `module A = B;`, and `check S in A;` in each test that uses it |
| `{ Fake -> Server }`, where both are machines | `replace Server with Fake in { Server }` |
| `init-condition e;`, `Lemma`, `Theorem`, `Proof`, `paxiom` | `init e;`, `lemma`, `theorem`, `proof`, `axiom` |
| `new_sends s => e` | `forall new (s: event) :: e` |

**The buffer.** A machine of P 3 takes its messages in the order in which they were sent to it. The default in P 4 will be a bag, which delivers them in any order, like a network. To keep the behaviour, `p migrate` writes `[buffer = queue]` at each machine that takes messages. Remove it from every machine that should work with a real network: this finds the bugs that need two messages to overtake each other. `p migrate --default-buffer` does not write it at all.

**Parameters of machines.** The start state of a machine takes no payload in P 4. Each part of the payload becomes a parameter, which no code can change. A field that only keeps such a part goes, and the parameter gets its name. If a name already means something else in the machine, the parameter is called `start_n` instead of `n`. The payload stays one parameter if the entry code uses it as a whole, or if `new M(f())` computes it.

Two things to know: a parameter stays a part of the state, so an exhaustive search can count more states than before if the entry code only looked at the payload once. And `p verify` cannot follow a machine with parameters that is created in a loop.

**Names of tests with parameters.** `p check` names each variant after the parameter, so `tcAccepted_nClients_1` is now `tcAccepted_nClients_value_1`. Scripts that select such a test with `-tc` need the new name.

## Project files

A `.pproj` becomes a `p.toml` ([Projects](PROJECTS.md)), and its files move:

| Before | After |
|---|---|
| `TwoPhaseCommit.pproj` | `p.toml` |
| `PSrc/`, and files anywhere else | `src/` |
| `PSpec/` | `spec/` |
| `PTst/` | `test/` |
| `.rs` files | `foreign/` |
| `<IncludeProject>../Common/Timer/Timer.pproj</IncludeProject>` | `Timer = { path = "../Common/Timer" }` under `[dependencies]` |

- **Names of other projects** get the name of the project in front, as each project has its own names now: `new Timer(this)` becomes `new Timer.Timer(this)`. An `import Timer.{eTimeOut};` at the top of a file gives you the short names back, one by one.
- **The tests of an included project** belong only to that project now. Run `p check` in its folder, or `p check --all`.
- **A file in `PTst/` goes to `src/`** if `src/` or `spec/` or another project uses something in it. They cannot see what is in `test/`.
- **The name** stays, if it is one: `my app` becomes `my_app`. If something in a project already has the name of a project that it uses, that project gets the name `TimerProject`.
- Files that `p` does not know stay where they are, such as a `README.md` or Java code in `PForeign/`. `<OutputDir>`, `<Target>` and comments in the `.pproj` go.
- `p check` needs no `--pproj` any more: run it in the folder of the project, or write `p check <folder>`.

The `.pproj` stays, with a warning that says why, if

- a file is not in the folder of its project, or belongs to two of them,
- two projects are in the same folder, or it already has a `p.toml`,
- two projects use names of each other,
- a project that others include has Rust code,
- two files would get the same place, or a file is already in `src/`, `spec/`, `test/` or `foreign/` that does not belong to the project.

## What a person has to decide

`p migrate` leaves these places as they are, and shows a warning (`E0090`) with the line for each of them, every time it runs:

| Place | What to write |
|---|---|
| `null` as a value, and types that can be `null` | the type `option[T]`, and `none` |
| `keys(m)`, where the code needs a sequence | `m.keys()` is a set; or collect the keys in a loop |
| the payload of a start state, if the machine stands behind an interface, or if it needs the same parameters as another machine but not all names are free | `machine M(x: T)` |
| `interface I(..)`, `A -> I` | the machine itself; `replace A with B in M` puts another machine in its place |
| `rename A to B in M` | `replace A with B in M` |
| `hidee`, `hidei` | nothing; give names that clash another name |
| `implementation` | nothing; a `module` holds the machines and a `test` runs them |
| `stateOf(m)` | `m is Waiting`, for each state that matters |
| a test of a model with a function without a body | a test with a block, and `define f(x) = ..;` in it |

Two more warnings are about things that the text does not show. They only come when a file changes:

- `choose(n)` can also be `n` in P 4. In P 3 it was at most `n - 1`. The checker of P 4 has always worked like this, so a model that you already used with P 4 needs no change. In a model that comes directly from P 3, write `choose(n - 1)`.
- C# and Java code cannot run in P 4 (`P0004`). Write these functions in P or in Rust.
