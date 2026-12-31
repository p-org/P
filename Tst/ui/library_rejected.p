//@ mode: compile-fail
//@ flags: --collecting
//@ verify-lsp: true

enum Color { RED, GREEN }

event eTick: int;

// `+` joins two sequences in a constant. The other operations do not work there.
const CUT = [1, 2].slice(0, 1); //~ ERROR E0214: the value of constant 'CUT' must be a constant, such as a number, a string or an enum value
//~ HELP use a function for other values
const ALL = {1}.union({2}); //~ ERROR E0214: the value of constant 'ALL' must be a constant, such as a number, a string or an enum value
//~ HELP use a function for other values
const TOTAL = [1, 2].sum(); //~ ERROR E0214: the value of constant 'TOTAL' must be a constant, such as a number, a string or an enum value
//~ HELP use a function for other values
const LARGEST = max(1, 2); //~ ERROR E0214: the value of constant 'LARGEST' must be a constant, such as a number, a string or an enum value
//~ HELP use a function for other values

machine Main {
    var nums: seq[int];
    var rows: seq[seq[int]];
    var ids: set[int];
    var words: set[string];
    var flags: seq[bool];
    var ages: map[string, int];
    var n: int;

    entry {
        // The operations of a sequence.
        n = nums.indexOf(1); //~ ERROR E0201: type mismatch: expected 'int', found 'option[int]'
        //~ HELP `if (var x = ..) { .. }` gives the value inside an option
        n = nums.indexOf("a").value(); //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        if (nums.indexOf(1) == -1) {} //~ ERROR E0201: 'indexOf' never gives a number below 0
        //~ HELP it gives 'none' for a missing element: write 's.indexOf(x) == none', or 'x in s'
        if (-1 != nums.indexOf(1)) {} //~ ERROR E0201: 'indexOf' never gives a number below 0
        //~ HELP it gives 'none' for a missing element: write 's.indexOf(x) == none', or 'x in s'
        if (nums.indexOf(1) >= 0) {} //~ ERROR E0201: incompatible operand types 'option[int]' and 'int' for relational operator
        //~ HELP it gives 'none' for a missing element: write 's.indexOf(x) == none', or 'x in s'
        nums = nums.slice(1); //~ ERROR E0202: 'slice' takes 2 arguments, found 1
        nums = nums.slice("a", true); //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        //~ ERROR E0201: type mismatch: expected 'int', found 'bool'
        n = nums.slice(0, 1); //~ ERROR E0201: type mismatch: expected 'int', found 'seq[int]'
        nums = nums + 1; //~ ERROR E0201: incompatible operand types 'seq[int]' and 'int' for '+'
        //~ HELP to add one element, write 's + [x]' or 's.append(x);'
        nums = nums + "a"; //~ ERROR E0201: incompatible operand types 'seq[int]' and 'string' for '+'
        nums = 1 + nums; //~ ERROR E0201: incompatible operand types 'int' and 'seq[int]' for '+'
        nums = nums + ["a"]; //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        nums = nums + flags; //~ ERROR E0201: incompatible operand types 'seq[int]' and 'seq[bool]' for '+'
        nums = nums + ids; //~ ERROR E0201: incompatible operand types 'seq[int]' and 'set[int]' for '+'
        n = nums + nums; //~ ERROR E0201: type mismatch: expected 'int', found 'seq[int]'
        nums = nums - nums; //~ ERROR E0201: incompatible operand types 'seq[int]' and 'seq[int]' for arithmetic operator
        nums.sum(); //~ ERROR E0211: nothing uses the value that 'sum' gives
        nums.concat(nums); //~ ERROR E0211: 'seq[int]' has no method 'concat'
        //~ HELP write 's + t'
        nums = nums.sublist(0, 1); //~ ERROR E0211: 'seq[int]' has no method 'sublist'
        //~ HELP write 's.slice(from, to)'
        n = nums.find(1).value(); //~ ERROR E0211: 'seq[int]' has no method 'find'
        //~ HELP write 's.indexOf(x)'
        n = nums.maximum(); //~ ERROR E0211: 'seq[int]' has no method 'maximum'
        //~ HELP write 'c.max()'

        // The operations of a set.
        ids = ids + ids; //~ ERROR E0201: incompatible operand types 'set[int]' and 'set[int]' for '+'
        //~ HELP for the elements of both, write 'a.union(b)'
        ids = ids - ids; //~ ERROR E0201: incompatible operand types 'set[int]' and 'set[int]' for arithmetic operator
        ids = ids.union(words); //~ ERROR E0201: type mismatch: expected 'set[int]', found 'set[string]'
        ids = ids.union(nums); //~ ERROR E0201: type mismatch: expected 'set[int]', found 'seq[int]'
        ids = ids.intersect({"a"}); //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        ids = ids.difference(1); //~ ERROR E0201: type mismatch: expected 'set[int]', found 'int'
        n = ids.isSubsetOf(ids); //~ ERROR E0201: type mismatch: expected 'int', found 'bool'
        ids.union(ids); //~ ERROR E0211: nothing uses the value that 'union' gives
        ids = ids.intersection(ids); //~ ERROR E0211: 'set[int]' has no method 'intersection'
        //~ HELP write 'a.intersect(b)'
        ids = ids.minus(ids); //~ ERROR E0211: 'set[int]' has no method 'minus'
        //~ HELP write 'a.difference(b)'
        if (ids.containsAll(ids)) {} //~ ERROR E0211: 'set[int]' has no method 'containsAll'
        //~ HELP write 'b.isSubsetOf(a)'
        ids.addAll(ids); //~ ERROR E0211: 'set[int]' has no method 'addAll'
        //~ HELP write 'a.union(b)'
        n = ids.indexOf(1); //~ ERROR E0211: 'set[int]' has no method 'indexOf'
        //~ HELP it has add, remove, contains, size, isEmpty, union, intersect, difference, isSubsetOf, sum, min, max

        // Numbers of the elements.
        n = flags.sum(); //~ ERROR E0211: 'sum' does not work on 'seq[bool]'
        n = flags.min(); //~ ERROR E0211: 'min' does not work on 'seq[bool]'
        n = words.sum(); //~ ERROR E0211: 'sum' does not work on 'set[string]'
        n = words.max(); //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        n = rows.max(); //~ ERROR E0211: 'max' does not work on 'seq[seq[int]]'
        n = ages.sum(); //~ ERROR E0211: 'map[string, int]' has no method 'sum'
        //~ HELP it has get, insertNew, remove, keys, values, contains, size, isEmpty
        n = [].sum(); //~ ERROR E0201: '[]' does not say what it holds, and nothing else here does
        //~ HELP give it a type: 'var x: seq[int] = [];'
        n = nums.min(0); //~ ERROR E0202: 'min' takes 0 arguments, found 1

        // The functions.
        n = min(1); //~ ERROR E0202: 'min' takes 2 arguments or more, found 1
        n = min(); //~ ERROR E0202: 'min' takes 2 arguments or more, found 0
        n = max(nums); //~ ERROR E0202: 'max' takes 2 arguments or more, found 1
        //~ HELP for the elements of a collection, write 'c.max()'
        n = max(ids); //~ ERROR E0202: 'max' takes 2 arguments or more, found 1
        //~ HELP for the elements of a collection, write 'c.max()'
        n = abs(1, 2); //~ ERROR E0202: 'abs' takes 1 argument, found 2
        n = abs(); //~ ERROR E0202: 'abs' takes 1 argument, found 0
        n = min(1, 2.0); //~ ERROR E0201: 'min' needs values of one type, found 'int' and 'float'
        n = min(1, "a", 2); //~ ERROR E0201: 'min' needs values of one type, found 'int' and 'string'
        n = min(true, false); //~ ERROR E0201: 'min' does not work on 'bool'
        n = min(RED, GREEN); //~ ERROR E0201: 'min' does not work on 'Color'
        n = min(nums, nums); //~ ERROR E0201: 'min' does not work on 'seq[int]'
        n = abs("a"); //~ ERROR E0201: 'abs' does not work on 'string'
        n = abs(none); //~ ERROR E0201: 'none' does not say what the option can hold, and nothing else here does
        //~ HELP give it a type: 'var x: option[int] = none;'
        n = min("a", "b"); //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        n = max(1, missing); //~ ERROR E0102: undefined identifier 'missing'
        min(1, 2); //~ ERROR E0201: nothing uses the value that 'min' gives
        abs(n); //~ ERROR E0201: nothing uses the value that 'abs' gives
        n = min; //~ ERROR E0102: undefined identifier 'min'
        min = 1; //~ ERROR E0102: undefined variable 'min'
        send this, eTick, 1;
    }
}

spec Watch observes eTick {
    var all: seq[int];

    on eTick do (n) {
        all = all + n; //~ ERROR E0201: incompatible operand types 'seq[int]' and 'int' for '+'
        //~ HELP to add one element, write 's + [x]' or 's.append(x);'
    }
}

test tc {
    system { Main };
    main Main;
}
