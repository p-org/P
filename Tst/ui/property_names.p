//@ mode: compile-fail
// Reports and proofs name these declarations, so each needs a name of its own. Events, functions
// and machines can have the same name.
event positive;
machine Main {
    var x: int;
    start state S {}
}
invariant positive: forall (m: Main) :: m.x > 0;
invariant again: forall (m: Main) :: m.x > 1;
invariant again: forall (m: Main) :: m.x > 2; //~ ERROR E0101
axiom limit: 1 > 0;
axiom limit: 2 > 0; //~ ERROR E0101
axiom axiom_2: 3 > 0;
axiom axiom_3: 4 > 0;
axiom positive: 5 > 0; //~ ERROR E0101
reachable again: exists (m: Main) :: m.x > 2; //~ ERROR E0101
lemma first {
    invariant inside: forall (m: Main) :: m.x > 3;
    invariant inside: forall (m: Main) :: m.x > 4; //~ ERROR E0101
}
theorem second {
    invariant inside: forall (m: Main) :: m.x > 5; //~ ERROR E0101
    invariant second: forall (m: Main) :: m.x > 6; //~ ERROR E0101
}
lemma first { //~ ERROR E0101
    invariant kept: forall (m: Main) :: m.x > 7;
}
invariant second: forall (m: Main) :: m.x > 8; //~ ERROR E0101
proof {
    prove kept; // Known, although there are two lemmas `first`.
}
test tc {
  system { Main };
  main Main;
}
