//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=invariants-not-checked, perSender=invariants-not-checked, bag=invariants-not-checked
//@ expect-property: invariant small: not checked: it reads spec `Other`, which test `tc` does not check
//@ expect-property: invariant zero: held
event eGo: int;
spec Other(most: int) observes eGo { var last: int; start state S { on eGo do (n: int) { last = n; } } }
spec Used observes eGo { var n: int; start state S { ignore eGo; } }
machine Main { start state S { entry { announce eGo, 1; } } }
invariant small: Other.last <= Other.most;
invariant zero: Used.n == 0;
test tc { system { Main }; main Main; check Used; }
