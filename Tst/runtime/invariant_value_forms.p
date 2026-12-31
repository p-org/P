//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant constants: held
//@ expect-property: invariant chosen: held
//@ expect-property: invariant changed: held
//@ expect-property: invariant not_in: held
//@ expect-property: invariant shared_names: held
//@ expect-property: invariant fields: held
//@ expect-property: invariant texts: held
//@ expect-property: invariant recursive: held
// Constants, `if (c) a else b`, `r with (f = a)`, `!in`, f-strings, enums that share the name of a
// value, and words such as `sent` as names of fields.
enum Color { RED, GREEN }
enum Light { GREEN, YELLOW }
const MOST = 1 + 1;
const START = (n = 0, color = Color.GREEN);
const USED = {1, MOST};

event ePut: (key: int, sent: bool, state: Color);

machine Store {
  var log: map[int, (n: int, color: Color)];
  var received: int;
  var light: Light;
  start state S {
    on ePut do (put: (key: int, sent: bool, state: Color)) {
      switch (put.state) {
        case GREEN { log[put.key] = START with (n = put.key); }
        case RED { log[put.key] = START; light = YELLOW; }
      }
      received += 1;
    }
  }
}
machine Main {
  start state S {
    entry {
      var store = new Store();
      send store, ePut, (key = 1, sent = true, state = GREEN);
      send store, ePut, (key = 2, sent = false, state = RED);
    }
  }
}

pure sum(n: int): int = if (n <= 0) 0 else n + sum(n - 1);
pure other(c: Color): Color = if (c == RED) GREEN else RED;

invariant constants: forall (s: Store) :: s.received <= MOST && s.log != {1: START};
invariant chosen: forall (s: Store, k: int) :: k in s.log ==> s.log[k].n == (if (k == MOST) 0 else k);
invariant changed: forall (s: Store, k: int) :: k in s.log ==> s.log[k] with (n = 0) == START;
invariant not_in: forall (s: Store, k: int) :: k in USED && k !in s.log ==> s.received < MOST;
invariant shared_names: forall (s: Store) :: s.light == GREEN || (s.light == YELLOW && 2 in s.log);
invariant fields: forall (put: ePut) :: put.sent == (put.state == GREEN) && other(other(put.state)) == put.state;
invariant texts: forall (s: Store) :: f"{s.received} of {MOST}" in {"0 of 2", "1 of 2", "2 of 2"};
invariant recursive: forall (s: Store) :: sum(s.received) == (if (s.received == MOST) 3 else s.received);
test tc { system { Main, Store }; main Main; }
