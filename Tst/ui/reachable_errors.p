//@ mode: compile-fail
// The condition is checked like that of an invariant.
machine Main {
    var x: int;
    start state S {}
}
reachable number: 1 + 1; //~ ERROR E0451
reachable unknown_field: exists (m: Main) :: m.y == 1; //~ ERROR E0205
reachable twice: exists (m: Main) :: m.x == 1;
reachable twice: exists (m: Main) :: m.x == 2; //~ ERROR E0101
proof {
    prove twice; //~ ERROR E0454
}
test tc {
  system { Main };
  main Main;
}
