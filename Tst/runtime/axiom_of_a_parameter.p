//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(AxiomViolation), perSender=bug(AxiomViolation), bag=bug(AxiomViolation)
//@ expect-message: Axiom 'enough' is false for size = 2
// The proof covers only sizes that satisfy the axiom. The message names the value of the test.
const size: int;
machine N { start state S {} }
machine Main {
  start state S { entry { var i: int; while (i < size) { new N(); i = i + 1; } } }
}
axiom enough: size > 2;
test tc(size_value: int in [2]) {
  system { Main, N };
  main Main;
  define size = size_value;
}
