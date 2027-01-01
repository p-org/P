// StaticError: quantifier body must be bool, and `before` compares two messages.

machine Node {
  var x: int;
  start state S {}
}

theorem bad_types {
  invariant non_bool_quant: forall (n: Node) :: n.x + 1;
  invariant bad_precedes: forall (a: int, b: int) :: a before b;
}
