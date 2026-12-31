//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'same' is false for s = Store(1), s.fast = true, s.at = (x = 3, y = 4), s.limit = 3
// The message shows what the value that `if` chose has read, and not the other one.
event eGo;
machine Store(limit: int) {
  var at: (x: int, y: int);
  var slow: (x: int, y: int);
  var fast: bool;
  start state S { on eGo do { at = (x = 3, y = 4); fast = true; } }
}
machine Main { start state S { entry { send new Store(3), eGo; } } }
invariant same: forall (s: Store) ::
  if (s.fast) s.at with (y = 5) == (x = s.limit, y = 4) else s.slow with (y = 1) == (x = 0, y = 1);
test tc { system { Main, Store }; main Main; }
