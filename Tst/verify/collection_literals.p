//@ verify: pass
//@ check: pass
// What a proof knows about collections written out.
enum tColor { RED, GREEN }
type tBox = (ids: set[int], log: seq[int]);
event eTick: int;
event eBox: tBox;

machine Main {
    var known: set[int] = {1, 2};
    var color: map[int, tColor] = {1: RED, 2: GREEN};
    var log: seq[int] = [];
    start state S {
        entry {
            var a = {3, 4};
            var m: map[int, set[int]] = {1: {}, 2: {5}};
            var e: set[int] = {};
            var box: tBox;
            known = {1, 2};
            color = {1: RED, 2: GREEN};
            assert 3 in a && 4 in a && !(5 in a) && a == {3, 4};
            assert 5 in m[2] && !(5 in m[1]) && !(3 in m);
            assert known.contains(2) && color[1] == RED && color.get(3, GREEN) == GREEN;
            assert !e.contains(1) && e == {};
            box = (ids = {7}, log = [8]);
            assert box.ids.contains(7) && box.log == [8];
            log = [1, 2];
            assert log == [1, 2] && log != [2, 1];
            send this, eTick, 1;
            send this, eBox, (ids = {1}, log = []);
        }
        on eTick do (n: int) {
            var m = {n: 1, n + 1: 2};
            assert m[n + 1] == 2 && m.contains(n) && !m.contains(n - 1);
        }
        on eBox do (b: tBox) { }
    }
}

invariant Ids: forall (m: Main) :: 1 in m.known && !(9 in m.known);

test tc {
  system { Main };
  main Main;
}
