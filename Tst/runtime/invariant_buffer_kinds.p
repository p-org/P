//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+symmetry, pex+scalarset, pex+bfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ schedules: 300
//@ expect-property: invariant queue_in_order: held
//@ expect-property: invariant per_sender_in_order: held
//@ expect-property: invariant bag_loses_nothing: held
// Each machine has its own kind of buffer, whatever the default is. What invariants know about the
// past follows the kind: `queue` gives messages in the order of their arrival, and `perSender` only
// those of one sender.
event eQ: (from: int, n: int);
event eP: (from: int, n: int);
event eB: (from: int, n: int);

machine Q [buffer = queue] { start state S { ignore eQ; } }
machine P [buffer = perSender] { start state S { ignore eP; } }
machine B [buffer = bag] { var got: int; start state S { on eB do { got = got + 1; } } }

machine Sender(id: int, q: Q, p: P, b: B) {
  start state S {
    entry {
      send p, eP, (from = id, n = 0);
      if (id == 1) {
        send p, eP, (from = id, n = 1);
        send q, eQ, (from = id, n = 0);
        send q, eQ, (from = id, n = 1);
      } else {
        send b, eB, (from = id, n = 0);
        send b, eB, (from = id, n = 0);
      }
    }
  }
}
machine Main {
  start state S {
    entry {
      var q: Q = new Q(); var p: P = new P(); var b: B = new B();
      new Sender(1, q, p, b);
      new Sender(2, q, p, b);
    }
  }
}
invariant queue_in_order: forall (a: eQ, b: eQ) :: a before b && received b ==> received a;
invariant per_sender_in_order: forall (a: eP, b: eP) :: a.from == b.from && a before b && received b ==> received a;
invariant bag_loses_nothing: forall (a: eB, b: eB, m: B) ::
  a != b ==> (m.got == 0 <==> inflight a && inflight b) && (m.got == 2 <==> received a && received b);
test tc { system { Q, P, B, Sender, Main }; main Main; }
