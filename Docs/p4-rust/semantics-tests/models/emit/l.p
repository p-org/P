event eGo; event eT; event eA: int; event eB: int; 
machine L { var x: int; var s: seq[int]; var ss: seq[seq[int]];
  fun k() : int { x = x + 1; return x; }
  fun h() { x = x + 100; raise eT; }
  start state S {
    on eGo do { ss += (0, default(seq[int])); ss += (1, default(seq[int])); s += (0,0); s += (0,0);s += (0,0);
      s[k() - 1] = k(); print format("idx {0} {1} {2}", s, x, 0); 
      x = 0; ss[k() - 1] += (0, k()); print format("ins {0} {1}", sizeof(ss[0]), sizeof(ss[1]));
      h(); print "after raise"; }
    on eT do { print "eT"; send this, eA, 1; goto T; }
    exit { send this, eB, 2; }
  }
  state T { on eA do (i: int) { print format("eA {0}", i); } on eB do (i: int) { print format("eB {0}", i); assert false, "END"; } }
}
machine Main { start state S { entry { var l: machine; l = new L(); send l, eGo; } } }
test tc [main=Main]: { Main, L };
