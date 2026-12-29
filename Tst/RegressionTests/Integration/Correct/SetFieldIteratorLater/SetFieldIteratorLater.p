// The item of a foreach can be a machine field, and it can be changed after the loop, in a later
// state. The set must keep its elements, so the field holds a copy of each one.
type tRec = (a: int, b: int);

machine Main {
  var s: set[tRec];
  var cur: tRec;
  var x: tRec;
  var sum: int;

  start state Init {
    entry {
      s += ((a = 1, b = 2));
      s += ((a = 3, b = 4));
      foreach (cur in s) {
        sum = sum + cur.a;
      }
      goto Changed;
    }
  }

  state Changed {
    entry {
      cur.a = 99;
      sum = 0;
      foreach (x in s) {
        sum = sum + x.a;
      }
      assert sum == 4, format("the set's elements changed after the loop: sum of a is {0}", sum);
    }
  }
}
