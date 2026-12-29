// The item of a foreach over a set can be a machine field whose type is a sequence or a map. A later
// handler changes the field in place. The set must keep its elements, so the field holds a copy.
event eGo;

machine Main {
  var ss: set[seq[int]];
  var k: seq[int];
  var y: seq[int];
  var mm: set[map[int, int]];
  var m: map[int, int];
  var z: map[int, int];

  start state Init {
    entry {
      var one: seq[int];
      var mo: map[int, int];
      one += (0, 7);
      ss += (one);
      mo[1] = 1;
      mm += (mo);
      foreach (k in ss) { }
      foreach (m in mm) { }
      send this, eGo;
    }

    on eGo do {
      var n: int;
      k += (0, 8);
      m[2] = 2;
      foreach (y in ss) {
        n = n + sizeof(y);
      }
      assert n == 1, format("an element of the set of sequences changed: {0}", ss);
      n = 0;
      foreach (z in mm) {
        n = n + sizeof(z);
      }
      assert n == 1, format("an element of the set of maps changed: {0}", mm);
    }
  }
}
