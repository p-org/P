//@ verify: unsupported
//@ check: skip
// PLean has no type for a value of any type.
event e;
machine Main {
    var x: any;
    start state S { entry { x = 3; assert x == 3; } ignore e; }
}
test tc {
  system { Main };
  main Main;
}
