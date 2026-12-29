// format reads its arguments in order: a sequence argument shows its value from when it was evaluated,
// even if a later argument is a call that changes it.
machine Main {
  var q: seq[int];

  fun Pop(): int {
    var x: int;
    x = q[0];
    q -= (0);
    return x;
  }

  start state Init {
    entry {
      var str: string;
      q += (0, 1);
      q += (1, 2);
      str = format("q={0} popped={1}", q, Pop());
      assert str == "q=(1, 2) popped=1", str;
    }
  }
}
