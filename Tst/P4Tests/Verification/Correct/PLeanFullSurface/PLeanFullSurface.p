// Gap-closing fixture: full PLean verification surface in P 4.0 syntax.

event ePing: Node;
event ePong: option[int];
ghost event eGhostAudit: int;

paxiom positive_quorum: forall (x: int) :: x > 0 ==> x >= 1;

machine Node {
  var peers: set[Node];
  var count: int;
  ghost var ghostSent: int;

  start state Idle {
    on ePing do (replyTo: Node) {
      var i: int;
      var p: Node;
      i = 0;
      while (i < 2)
        invariant bound: i >= 0 && i <= 2;
        done_with i >= 2;
        decreasing 2 - i;
      {
        i = i + 1;
      }
      foreach (p in peers)
        invariant sent_ok: new_sends e => inflight e;
      {
        send p, ePong, default(option[int]);
      }
      ghost send this, eGhostAudit, count;
      ghostSent = ghostSent + 1;
    }

    on ePong do (v: option[int]) {
      count = count + 1;
    }
  }
}

init-holds forall (n: Node) :: n.count == 0 && stateOf(n) == 0;

Lemma helpers {
  invariant non_neg: forall (n: Node) :: n.count >= 0;
}

Theorem safety {
  invariant pong_after_ping:
    forall (q: ePong) :: received(q) ==> exists (p: ePing) :: sent p && p ≺ q && p <~ q;
}

Proof MainProof {
  prove helpers;
  prove safety using helpers;
}
