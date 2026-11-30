// A foreign function returns a sequence that it also keeps in a static field. P code that changes
// the value it got back must not change the sequence foreign code keeps: a value returned from
// foreign code is copied, as the return value of a P function is.
fun ForeignKeep(v: int): seq[int];
fun ForeignHeld(): seq[int];

machine Main {
  start state Init {
    entry {
      var s: seq[int];
      var t: seq[int];
      s = ForeignKeep(7);
      s += (1, 9);
      assert sizeof(s) == 2, format("the local sequence lost its element: {0}", s);
      t = ForeignHeld();
      assert sizeof(t) == 1, format("the sequence foreign code kept changed: {0}", t);
      assert t[0] == 7, format("the sequence foreign code kept changed: {0}", t);
    }
  }
}
