enum Col { RED = 5, GREEN = 1 }
event eGo; event eY: int; event eZ; event eSpec; event eR: tP;
type tP = (n: int, l: seq[int]);
fun ext(i: int) : int;
machine K { var n: int; start state S { entry (p: tP) { n = p.n; } on eY do (i: int) { n = i; } } }
machine L {
  var ticks: int; var k1: machine; var k2: machine; var b: bool; var c: int;
  start state S {
    on eGo do { k1 = new K((n = 3, l = default(seq[int]))); k2 = new K((n = 4, l = default(seq[int]))); send k2, eY, 9; 
      if ($) { b = true; } c = choose(5); 
      goto W; }
    on null do { ticks = ticks + 1; if (ticks > 2) { raise halt; } }
  }
  state W { entry { receive { case eY: (i: int) { c = i; } } } on null do { ticks = ticks + 100; } }
}
spec SAss observes eSpec { var c: Col; var x: int; start state S { on eSpec do { assume c == RED; assert c == GREEN, "default colour"; assert false, "SPEC REACHED END"; } } }
machine Main { start state S { entry { var l: machine; l = new L(); send l, eGo; announce eSpec; } } }
test tc [main=Main]: assert SAss in { Main, L, K };
machine Quiet { start state S { entry { announce eSpec; } } }
