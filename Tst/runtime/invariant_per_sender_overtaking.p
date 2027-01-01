//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ schedules: 300
//@ expect-message: Invariant 'in_order' is false
//@ expect-property: invariant one_sender: held
// Messages of different senders can overtake each other in a `perSender` buffer, also equal ones.
event eGo: int;
machine P [buffer = perSender] { start state S { ignore eGo; } }
machine Sender(p: P) { start state S { entry { send p, eGo, 1; } } }
machine Main {
  start state S { entry { var p: P = new P(); new Sender(p); new Sender(p); send p, eGo, 2; send p, eGo, 3; } }
}
invariant in_order: forall (a: eGo, b: eGo) :: a.payload == b.payload && a before b && received b ==> received a;
invariant one_sender: forall (a: eGo, b: eGo) ::
  a.payload == 2 && b.payload == 3 && received b ==> received a;
test tc { system { P, Sender, Main }; main Main; }
