// send, raise and announce accept several payload arguments for an event whose payload is a
// tuple, and pass them as one tuple, as goto and new do. The tuple holds copies: changing a
// variable after passing it does not change the payload.
event eSend: (int, seq[int]);
event eRaise: (int, bool);
event eAnn: (int, int);

spec Watch observes eAnn {
  start state Init {
    on eAnn do (p: (int, int)) {
      assert p.0 == 3 && p.1 == 4, format("announced {0}, expected (3, 4)", p);
    }
  }
}

machine Main {
  var s: seq[int];
  start state Init {
    entry {
      s += (0, 7);
      send this, eSend, 1, s;
      s += (1, 8);
      announce eAnn, 3, 4;
    }
    on eSend do (p: (int, seq[int])) {
      assert p.0 == 1 && sizeof(p.1) == 1 && p.1[0] == 7, format("received {0}, expected (1, (7))", p);
      raise eRaise, 2, true;
    }
    on eRaise goto Done;
  }

  state Done {
    entry (p: (int, bool)) {
      assert p.0 == 2 && p.1, format("raised {0}, expected (2, true)", p);
    }
  }
}

test DefaultImpl [main=Main]: assert Watch in { Main };
