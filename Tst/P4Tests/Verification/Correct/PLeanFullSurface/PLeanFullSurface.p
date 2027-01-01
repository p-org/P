// Gap-closing fixture: full PLean verification surface in P 4.0 syntax.

event ePing: Node;
event ePong: option[int];
ghost event eGhostAudit: int;

axiom positive_quorum: forall (x: int) :: x > 0 ==> x >= 1;

machine Node [buffer = queue] {
  var peers: set[Node];
  var count: int;
  ghost var ghostSent: int;

  start state Idle {
    on ePing do (replyTo: Node) {
      var i: int;
      i = 0;
      while (i < 2)
        invariant bound: i >= 0 && i <= 2;
        done_with i >= 2;
        decreasing 2 - i;
      {
        i = i + 1;
      }
      for (p in peers)
        invariant sent_ok: forall new (e: event) :: inflight e;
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

init forall (n: Node) :: n.count == 0 && n is Idle;

lemma helpers {
  invariant non_neg: forall (n: Node) :: n.count >= 0;
}

theorem safety {
  invariant pong_after_ping:
    forall (q: ePong) :: received(q) ==> exists (p: ePing) :: sent p && p before q;
}

proof MainProof {
  prove helpers;
  prove safety using helpers;
}
