// StaticError: concrete handler reads a ghost variable in control flow / concrete send.
// Must fail p-sema Pass 4 ghost-isolation check.

event eTick: int;

machine Node {
  var x: int;
  ghost var g: int;

  start state S {
    on eTick do (v: int) {
      if (g > 0) {
        x = g;
      }
      send this, eTick, g;
    }
  }
}
