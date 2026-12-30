event eT: int; event eNum: int; event eX; event eDef; event eU: any;
type tR = (a: int, b: seq[int]);
machine T { start state S { on eNum do (n: int) { print format("T got {0}", n); } } }
machine L {
  var t: machine; var x: int; var any1: any; var any2: any; var nul: machine; var q: event;
  fun big() : int { var r: int; var j: int; r = 1; while (j < 61) { r = r * 2; j = j + 1; } return (r - 1) + r + r + r; }
  start state S {
    entry (y: machine) { t = y; }
    on eT do (k: int) {
      var i: int; var m: int; var s: seq[int]; var tup: tR; var st: string; var e: event;
      if (k == 0) { send t, eNum, 7; x = 99; assert false, "after send"; }
      if (k == 1) { x = big(); x = x + 1; print format("ovf {0}", x); }
      if (k == 2) { x = 0 - big(); x = x - 1; m = -1; print format("div {0}", x / m); }
      if (k == 3) { any1 = "hello"; i = any1 as int; print format("cast gave {0}", i); }
      if (k == 4) { any1 = (a = 1, b = s); tup = any1 as tR; print format("tupcast {0}", tup.a); }
      if (k == 5) { send t, e; print "sent null event"; }
      if (k == 6) { i = choose(0); print format("choose0 {0}", i); }
      if (k == 7) { s += (0, 1); s += (1, 2); print format("fmt {0} {1} {2}", s, (a = 1, b = s), t); }
      if (k == 8) { send nul, eNum, 1; print "sent to null"; }
      if (k == 9) { any1 = 1; any2 = 1; print format("any eq {0}", any1 == any2); any1 = s; s += (0, 5); any2 = s; print format("any seq neq {0}", any1 == any2); }
      if (k == 10) { raise eDef; }
      if (k == 11) { assume false; print "after assume"; }
      if (k == 12) { i = 3; x = 0; while (i > 0) { i = i - 1; if (i == 1) { continue; } x = x + 10; } print format("loop {0}", x); }
      if (k == 13) { print format("{0} {1}", 1, 2); }
      if (k == 14) { print format("f {0} {1}", 1.0, 2.5); }
      if (k == 15) { print format("rem {0} {1}", (0 - 7) / 2, (0 - 7) % 2); }
      if (k == 16) { goto B; }
    }
    on eX do { assert false, "END"; }
    defer eDef;
    exit { x = x + 1000; print format("exit S {0}", x); }
  }
  state B { entry { print "enter B"; } on eDef do { print "got eDef"; } ignore eT; on eX do { assert false, "END"; } }
}
machine Main { start state S { entry { var t: machine; var l: machine; t = new T(); l = new L(t); send l, eT, 777; send l, eX; } } }
test tc [main=Main]: { Main, L, T };
