//@ verify: pass
//@ check: skip
// Properties can speak about the values of a foreign type.
event e;
type tKey;
pure rank(k: tKey): int;
axiom axiom_0: forall (a: tKey, b: tKey) :: rank(a) == rank(b) ==> a == b;
machine Main {
    start state S { ignore e; }
}
invariant ranks_differ: forall (a: tKey, b: tKey) :: a != b ==> rank(a) != rank(b);
test tc {
  system { Main };
  main Main;
}
