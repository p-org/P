//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant condition: held
//@ expect-property: invariant both_values: held
//@ expect-property: invariant collection: held
//@ expect-property: invariant numbers: held
//@ expect-property: invariant in_a_function: held
//@ expect-property: invariant some: held
//@ expect-property: invariant fixed: held
// An `if` limits a variable if it does so on both sides.
const FEW = [2, 9];
event eGo;
machine Main {
  var m: map[int, int]; var xs: seq[int]; var ready: bool;
  start state S {
    entry { send this, eGo; m[9] = 1; }
    on eGo do { m[2] = 1; xs = [9, 2]; ready = true; }
  }
}
pure known(p: Main, k: int): bool = if (p.ready) k in p.xs else k == 9;
invariant condition: forall (p: Main, k: int) :: if (k in p.m) p.m[k] == 1 else true;
invariant both_values: forall (p: Main, k: int) :: (if (p.ready) k in p.xs else k == 9) ==> k in p.m;
invariant collection: forall (p: Main, k: int) :: k in (if (p.ready) p.xs else [9]) ==> k in FEW;
invariant numbers: forall (p: Main, i: int) :: 0 <= i && i < (if (p.ready) 2 else 0) ==> p.xs[i] in p.m;
invariant in_a_function: forall (p: Main, k: int) :: known(p, k) ==> p.m[k] == 1;
invariant some: forall (p: Main) :: exists (k: int) :: if (p.ready) k in p.xs && k < 5 else k == 9 && k in p.m;
invariant fixed: forall (p: Main, k: int) :: (if (true) k in p.m else k > 0) ==> k in FEW;
test tc { system { Main }; main Main; }
