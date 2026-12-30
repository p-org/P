enum Col { AA = 0, BB = 1 }
type tR = (a: int, l: seq[int]);
event eT: int; event eDef: int; event eP: tR; event eEnd; event eQ: seq[int];
machine L {
  var r: tR; var rr: tR; var m: map[int, tR]; var s: set[int]; var q: seq[int]; var f: float; var c: Col; var mm: map[int, map[int,int]]; var x: int;
  fun bump() : int { x = x + 1; return x; }
  fun chg() : int { q[0] = 77; x = x + 100; return x; }
  fun early(i: int) : (a: int, b: bool) { if (i > 3) { return (a = i, b = true); } return (a = 0 - i, b = false); }
  fun jump(i: int) { if (i == 1) { goto B, (a = i, l = q); } print "no jump"; }
  start state S {
    entry { print "entry S"; }
    exit { print format("exit S x={0}", bump()); }
    defer eDef;
    on eT do (k: int) {
      var i: int; var j: int; var t: tR;
      q += (0, 10); q += (0, 20); q += (2, 30); q += (1, 15); print format("q {0}", q); q -= (1); print format("q {0}", q);
      r.l = q; r.a = 5; rr = r; rr.l[0] = 99; print format("copy {0} {1}", r.l, rr.l);
      m[3] = r; m[1] = rr; m[3].l[1] = 42; print format("m {0} {1} {2}", m[3].l, r.l, keys(m)); 
      foreach (i in s) { print "never"; }
      s += (3); s += (1); s += (2); foreach (i in s) { j = j * 10 + i; } print format("foreach {0} left {1}", j, sizeof(s));
      q += (0, 6); print format("q {0}", q);
      foreach (i in keys(m)) { j = j + i; m -= (i); } print format("mapforeach {0} {1}", j, sizeof(m));
      mm[1] = default(map[int,int]); mm[1][2] = 3; mm[1] += (4, 5); print format("mm {0} {1}", mm[1][2], sizeof(mm[1]));
      i = x + chg() + x; print format("order {0} x={1} q0={2}", i, x, q[0]);
      print format("tern {0}", early(2).a + early(5).a);
      f = 7.0; f = f / 2.0; print format("f {0} {1}", f, (f to int)); print format("neg {0}", ((0.0 - 2.5) to int));
      c = BB; print format("enum {0} {1}", c to int, c == BB);
      if (false && (1 / (x - x)) == 1) { print "no"; } print format("sc {0}", true || (1 / (x - x)) == 1);
      while (true) { i = i + 1; if (i % 2 == 0) { continue; } if (i > 1000) { break; } }
      print format("i {0} in {1} {2}", i, 3 in m, 42 in q);
      print format("str {0} {1}", "b" > "a", "abc" + "d");
      jump(0); jump(1); print "unreachable";
    }
    on eEnd goto C with { print "trans"; }
  }
  state B { entry (p: tR) { print format("entry B {0} {1}", p.a, p.l); raise eQ, p.l; } on eQ do (z: seq[int]) { print format("eQ {0} state B", z); } 
    on eDef do (n: int) { print format("def {0}", n); if (n == 2) { goto S; } }
    on eT goto C with (k: int) { print format("transfn {0}", k); }
    exit { print "exit B"; } }
  state C { entry { print "entry C"; } on eDef do (n: int) { print format("defC {0}", n); } on eEnd do { raise halt; } on eT do { assert false, "END"; } on halt do { print "halt handled"; } }
}
machine Main { start state S { entry { var l: machine; l = new L(); send l, eDef, 1; send l, eDef, 2; send l, eDef, 3; send l, eT, 1; send l, eEnd; send l, eDef, 4; send l, eEnd; send l, eT, 9; } } }
test tc [main=Main]: { Main, L };
