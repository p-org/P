//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'slow' is false for f = Fast(1), f.speed = 9
// With `replace A with B in M`, `new A(..)` runs the code of B. `forall (b: B)` covers that machine,
// and `forall (a: A)` does not, as with a binding.
event eGo;
machine Slow(speed: int) { ignore eGo; }
machine Fast(speed: int) { ignore eGo; }
machine Driver { entry { send new Slow(9), eGo; } }
invariant none: forall (s: Slow) :: false;
invariant slow: forall (f: Fast) :: f.speed < 5;
test tc { system replace Slow with Fast in { Driver, Slow }; main Driver; }
