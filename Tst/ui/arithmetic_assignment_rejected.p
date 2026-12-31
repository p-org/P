//@ mode: compile-fail
//@ flags: --collecting
//@ verify-lsp: true

param limit: int;

machine Main {
    var n: int;
    var f: float;
    var s: string;
    var b: bool;
    var nums: seq[int];
    var ids: set[int];
    var m: map[int, int];
    ghost var steps: int;

    start state S {
        entry {
            n += 1.5; //~ ERROR E0201: expected 'int', found 'float'
            f -= 1; //~ ERROR E0201: expected 'float', found 'int'
            n += (true); //~ ERROR E0201: expected 'int', found 'bool'
            s += 1; //~ ERROR E0201: expected 'string', found 'int'
            s *= "a"; //~ ERROR E0211: '*=' does not work on 'string'
            b += true; //~ ERROR E0211: '+=' does not work on 'bool'
            ids += 5; //~ ERROR E0211: '+=' does not work on 'set[int]'
            //~ HELP to add an element to a set, write 's += (x);'
            nums += 5; //~ ERROR E0211: '+=' does not work on 'seq[int]'
            m += 5; //~ ERROR E0211: '+=' does not work on 'map[int, int]'
            nums *= 2; //~ ERROR E0211: '*=' does not work on 'seq[int]'
            nums += (5); //~ ERROR E0211: requires set, found 'seq[int]'
            n += (1, 2); //~ ERROR E0211: requires seq or map, found 'int'
            missing += 1; //~ ERROR E0102: undefined variable 'missing'
            limit += 1; //~ ERROR E0206: cannot assign to global param 'limit'
            m["a"] += 1; //~ ERROR E0201: expected 'int', found 'string'
            n += steps; //~ ERROR E0452
            steps += n;
            steps += Next(); //~ ERROR E0452
        }
    }

    fun Next(): int { return 1; }
}
