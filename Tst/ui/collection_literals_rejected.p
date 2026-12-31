//@ mode: compile-fail
//@ flags: --collecting
// Collections written out without a type, or with parts that do not fit.

enum tColor { RED, GREEN }
event eIds: set[int];
event ePair: (seq[int], map[int, int]);
event eNamed: (ids: set[int], log: seq[int]);

fun Take(xs: seq[int], m: map[int, bool]) { }
fun Give(): set[int] {
    return []; //~ ERROR E0201: '[]' is a sequence, but the type here is 'set[int]'
    //~ HELP write '{}'
}
pure Known(): set[int] = {"a"}; //~ ERROR E0201: type mismatch: expected 'int', found 'string'

machine A { start state S { } }
machine B receives eIds; { start state S { on eIds do { } } }

machine Main {
    var x: int;
    var late: seq[int] = [1, x]; //~ ERROR E0214: must be a constant
    var called: seq[int] = [Give().size()]; //~ ERROR E0214: must be a constant
    var same: map[string, int] = {"a": 1, "b": 2, "a": 3}; //~ ERROR E0215: this key is already in the map
    //~ HELP remove one of the two
    var bare = {}; //~ ERROR E0201: '{}' does not say what it holds
    var wrong: map[int, int] = {1: true}; //~ ERROR E0201: type mismatch: expected 'int', found 'bool'

    start state S {
        entry {
            NoType();
            Elements();
            Places();
            Keys();
        }
    }

    fun NoType() {
        var a = []; //~ ERROR E0201: '[]' does not say what it holds, and nothing else here does
        //~ HELP give it a type: 'var x: seq[int] = [];'
        var b = {}; //~ ERROR E0201: '{}' does not say what it holds, and nothing else here does
        //~ HELP give it a type: 'var x: set[int] = {};'
        var c: any = []; //~ ERROR E0201: '[]' does not say what it holds
        var d = [[], [1]]; //~ ERROR E0201: '[]' does not say what it holds
        var e = [null, this]; //~ ERROR E0201: 'null' does not say what the collection holds
        var f = (1, {}); //~ ERROR E0201: '{}' does not say what it holds
        for (x1 in {}) { } //~ ERROR E0201: '{}' does not say what it holds
        assert [].isEmpty(); //~ ERROR E0201: '[]' does not say what it holds
        assert [] == []; //~ ERROR E0201: '[]' does not say what it holds
        // No second error for something that has no type.
        a = [1];
        assert a.size() + f.0 == 0;
    }

    fun Elements() {
        var a = [1, "two", 3]; //~ ERROR E0201: type mismatch: the first element has type 'int', but this has type 'string'
        //~ HELP declare the type of the collection if it holds both
        var b = {1: 2, 3: false}; //~ ERROR E0201: the first element has type 'int', but this has type 'bool'
        var c: set[int] = {1, 2.5}; //~ ERROR E0201: type mismatch: expected 'int', found 'float'
        var d: set[int] = [1, 2]; //~ ERROR E0201: type mismatch: expected 'set[int]', found 'seq[int]'
        var e: map[int, int] = {1, 2}; //~ ERROR E0201: type mismatch: expected 'map[int, int]', found 'set[int]'
        var f: seq[set[int]] = [{1}, {true}]; //~ ERROR E0201: type mismatch: expected 'int', found 'bool'
        var g: map[int, seq[int]] = {1: {}}; //~ ERROR E0201: '{}' is a set or a map, but the type here is 'seq[int]'
        //~ HELP write '[]'
        var h = [new A(), new B()]; //~ ERROR E0201: the first element has type 'A', but this has type 'B'
        var i: int = [1]; //~ ERROR E0201: type mismatch: expected 'int', found 'seq[int]'
        var j: seq[int] = [Missing(), 2]; //~ ERROR E0105: undefined function 'Missing'
        a = [1, 2];
        assert i in [1, 2] && d == {} && j == [];
    }

    fun Places() {
        var log: seq[int];
        Take([true], {}); //~ ERROR E0201: type mismatch: expected 'int', found 'bool'
        Take({}, {}); //~ ERROR E0201: '{}' is a set or a map, but the type here is 'seq[int]'
        send this, eIds, {"a"}; //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        send this, ePair, [], []; //~ ERROR E0201: '[]' is a sequence, but the type here is 'map[int, int]'
        send this, eNamed, (ids = {}, log = {}); //~ ERROR E0201: '{}' is a set or a map, but the type here is 'seq[int]'
        log.append([]); //~ ERROR E0201: '[]' is a sequence, but the type here is 'int'
        var known: Unknown = []; //~ ERROR E0104
        known = {};
        Take([], {}, []); //~ ERROR E0202
        Nowhere([], {}); //~ ERROR E0105: undefined function 'Nowhere'
        send this, eIds, {}, []; //~ ERROR E0202
        send this, late, []; //~ ERROR E0201: expected 'event', found 'seq[int]'
        send this, eMissing, []; //~ ERROR E0102
        new Missing({}); //~ ERROR E0108
        goto S, {}; //~ ERROR E0202
        goto Nowhere, []; //~ ERROR E0106
        log = {}; //~ ERROR E0201: '{}' is a set or a map, but the type here is 'seq[int]'
        assert log == {1}; //~ ERROR E0201: incomparable types 'seq[int]' and 'set[int]'
        assert 1 + [1] == 2; //~ ERROR E0201: incompatible operand types 'int' and 'seq[int]'
    }

    fun Keys() {
        var n: int;
        var a = {1: "a", 2: "b", 1: "c"}; //~ ERROR E0215: this key is already in the map
        var b = {RED: 1, GREEN: 2, RED: 3}; //~ ERROR E0215: this key is already in the map
        var c = {(1, -2): 1, (1, -2): 2}; //~ ERROR E0215: this key is already in the map
        var d = {{1, 2}: 1, {2, 1, 1}: 2}; //~ ERROR E0215: this key is already in the map
        var e = {0.0: 1, -0.0: 2}; //~ ERROR E0215: this key is already in the map
        // These can be different when the model runs.
        var f = {n: 1, n + 1: 2, 3: 4};
        // A set may name an element twice.
        var g = {1, 1};
    }
}
