//@ mode: compile-fail
// Each error is reported once, and the next declaration is still read.
reachable: true; //~ ERROR E0010
reachable no_colon true; //~ ERROR E0010
reachable no_body: ; //~ ERROR E0010
invariant first: true reachable second: true; //~ ERROR E0011
invariant second: true true //~ ERROR E0011
reachable after_it true; //~ ERROR E0010
machine Main { start state S {} }
test tc {
  system { Main };
  main Main;
}
