event eA: int; event eB: machine;
spec SA observes eA { start state S { on eA do (x: int) { assert x != 2, "saw 2"; } } }
machine B { start state S { on eA do (x: int) { send this, eB, this as machine; } on eB do (m: machine) { announce eA, 2; } } }
machine Main { start state S { entry { var b: B; b = new B(); send b, eA, 1; } } }
test tcMain [main=Main]: union (assert SA in {Main}), {B};
test tcB [main=Main]: union {Main}, (assert SA in {B});
