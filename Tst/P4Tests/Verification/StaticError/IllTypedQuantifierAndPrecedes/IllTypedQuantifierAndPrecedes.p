// StaticError: quantifier body must be bool, and causal precedence `≺` requires event instances.

machine Node {
  var x: int;
  start state S {}
}

Theorem bad_types {
  invariant non_bool_quant: forall (n: Node) :: n.x + 1;
  invariant bad_precedes: forall (a: int, b: int) :: a ≺ b;
}
