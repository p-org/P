// The item of a foreach can be a machine field. A function that the loop calls changes the field in
// place. The field must hold a copy of each element, so the set keeps its elements.
type tRec = (a: int, b: int);

machine Main {
  var s: set[tRec];
  var cur: tRec;
  var x: tRec;
  var sum: int;

  fun Bump() {
    cur.a = cur.a + 10;
  }

  start state Init {
    entry {
      s += ((a = 1, b = 2));
      s += ((a = 3, b = 4));
      foreach (cur in s) {
        Bump();
      }
      sum = 0;
      foreach (x in s) {
        sum = sum + x.a;
      }
      assert sum == 4, format("the set's elements changed while iterating: sum of a is {0}", sum);
    }
  }
}
