//@ verify: unsupported
//@ check: skip
// PLean knows no value of a foreign type.
event e;
type tKey;
machine Main {
    var k: tKey;
    start state S { ignore e; }
}
test tc {
  system { Main };
  main Main;
}
