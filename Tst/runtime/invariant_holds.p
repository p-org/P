//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant one_grant: held
//@ expect-property: invariant grant_numbers: held
//@ expect-property: invariant waiting_is_not_holder: held
//@ expect-property: invariant order: held
// A lock server. Every kind of question an invariant can ask about messages is used once.
event eAcq: (who: Client);
event eGrant: (n: int);
event eRel: (who: Client);

machine Server {
  var holder: Client;
  var busy: bool;
  var waiting: seq[Client];
  var grants: int;
  start state S {
    on eAcq do (p: (who: Client)) {
      if (busy) { waiting += (sizeof(waiting), p.who); }
      else { busy = true; give(p.who); }
    }
    on eRel do (p: (who: Client)) {
      var next: Client;
      if (sizeof(waiting) > 0) {
        next = waiting[0];
        waiting -= (0);
        give(next);
      } else { busy = false; }
    }
  }
  fun give(c: Client) {
    holder = c;
    grants = grants + 1;
    send c, eGrant, (n = grants,);
  }
}

machine Client {
  start state Init {
    entry (s: Server) { server = s; send s, eAcq, (who = this,); }
    on eGrant do { send server, eRel, (who = this,); }
  }
  var server: Server;
}

machine Main {
  start state Init {
    entry { var s: Server; s = new Server(); new Client(s); new Client(s); }
  }
}

invariant one_grant: forall (a: eGrant, b: eGrant) :: inflight a && inflight b ==> a == b;
invariant grant_numbers: forall (e: eGrant, s: Server) :: sent e ==> 0 < e.n && e.n <= s.grants;
invariant waiting_is_not_holder:
  forall (s: Server, i: int) :: 0 <= i && i < sizeof(s.waiting) ==> s.waiting[i] != s.holder;
invariant order: forall (a: eGrant, b: eGrant) :: a <~ b ==> a.n < b.n;

test tc [main=Main]: { Main, Server, Client };
