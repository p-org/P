//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=invariants-not-checked, perSender=invariants-not-checked, bag=invariants-not-checked
//@ expect-property: invariant open_else: not checked: `k` can have too many values
//@ expect-property: invariant open_condition: not checked: `k` can have too many values
//@ expect-property: invariant message: not checked: it chooses a message with `if`
//@ expect-property: invariant fine: held
// The `else` part leaves `k` open, or the condition reads an entry that may be missing for any `k`.
event eGo: int;
machine Main {
  var m: map[int, int]; var ready: bool;
  start state S { entry { m[1] = 1; send this, eGo, 1; send this, eGo, 1; } ignore eGo; }
}
invariant open_else: forall (p: Main, k: int) :: (if (p.ready) k in p.m else k > 0) ==> k > 0;
invariant open_condition: forall (p: Main, k: int) :: if (p.m[k] == 1) k in p.m else true;
invariant message: forall (a: eGo, b: eGo) :: (if (received a) b else a).payload == 1;
invariant fine: forall (a: eGo, b: eGo) :: (if (received a) b.payload else a.payload) == 1;
test tc { system { Main }; main Main; }
