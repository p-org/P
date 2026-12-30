enum Col { RED = 5, GREEN = 1, BLUE = 3 }
event eGo;
event eNum: int;
event eStr: string;
event eX;
machine T { 
  var got: int;
  start state S { on eNum do (n: int) { got = n; print format("GOT {0}", n); } on eX do { print "GOT eX"; } } }

machine L {
  var t: machine;
  var log: seq[int];
  start state S {
    entry (x: machine) { t = x; }
    on eGo do { run(); }
    on eX do { assert false, "END"; }
  }
  fun note(i: int) : int { log += (sizeof(log), i); return i; }
  fun getset(i: int) : set[int] { var s: set[int]; log += (sizeof(log), i); return s; }
  fun idx(_m: map[int,int], _k: int) : int { return _m[_k]; }
  fun divi(a: int, _l: int) : int { return a / _l; }
  fun sub2(a: int, _arg0: int) : int { return a - _arg0; }
  fun swap(_arg0: int, _arg1: int) : int { return sub2(_arg1, _arg0); }
  fun run() {
    var ev: event; var c: Col; var ss: set[string]; var s: string; var out: string; var a: any; var b: bool;
    // 1 dynamic event with payload
    ev = eNum;
    send t, ev, 42;
    // 2 enum default
    print format("enum default {0}", c);
    // 3 shadow
    print format("div 100/5 = {0}", divi(100, 5));
    print format("swap(1,10) = 10-1 = {0}", swap(1, 10));
    // 4 'in' evaluation order
    b = note(1) in getset(2);
    print format("order {0}", log);
    // 5 string set order
    ss += ("zeta"); ss += ("alpha"); ss += ("mid");
    foreach (s in ss) { out = out + s + " "; }
    print format("set order {0}", out);
    // 6 event equality
    ev = eNum;
    print format("ev==eNum {0}", ev == eNum);
    print format("null ev == halt {0}", (default(event) == halt));
    // 7 bad cast
    a = "hello";
    send this, eX;
  }
}
machine Main { start state S { entry { var t: machine; var l: machine; t = new T(); l = new L(t); send l, eGo; } } }
test tc [main=Main]: { Main, L, T };
