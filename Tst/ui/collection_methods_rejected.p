//@ mode: compile-fail
//@ flags: --collecting
//@ verify-lsp: true

machine Main {
    var nums: seq[int];
    var ids: set[int];
    var ages: map[string, int];
    ghost var past: seq[int];
    var n: int;

    start state S {
        entry {
            // The parts must have the right types.
            nums.append("a"); //~ ERROR E0201: expected 'int', found 'string'
            nums.insert("a", 1); //~ ERROR E0201: expected 'int', found 'string'
            nums.removeAt(true); //~ ERROR E0201: expected 'int', found 'bool'
            ids.add(true); //~ ERROR E0201: expected 'int', found 'bool'
            ids.remove("a"); //~ ERROR E0201: expected 'int', found 'string'
            ages.insertNew("a", "b"); //~ ERROR E0201: expected 'int', found 'string'
            ages.remove(1); //~ ERROR E0201: expected 'string', found 'int'
            n = ages.get(1, 2); //~ ERROR E0201: expected 'string', found 'int'
            n = ages.get("a", "b"); //~ ERROR E0201: expected 'int', found 'string'
            if (nums.contains("a")) {} //~ ERROR E0201: expected 'int', found 'string'
            n = ages.keys(); //~ ERROR E0201: expected 'int', found 'set[string]'
            ids = ages.values(); //~ ERROR E0201: expected 'set[int]', found 'seq[int]'
            var s: string = nums.popFront(); //~ ERROR E0201: expected 'string', found 'int'

            // Unknown methods and wrong numbers of arguments.
            nums.push(1); //~ ERROR E0211: 'seq[int]' has no method 'push'
            //~ HELP write 's.append(x)'
            nums.remove(1); //~ ERROR E0211: 'seq[int]' has no method 'remove'
            //~ HELP write 's.removeAt(i)'
            ids.append(1); //~ ERROR E0211: 'set[int]' has no method 'append'
            //~ HELP write 's.add(x)'
            ages.put("a", 1); //~ ERROR E0211: 'map[string, int]' has no method 'put'
            //~ HELP write 'm[k] = v'
            n = nums.length(); //~ ERROR E0211: 'seq[int]' has no method 'length'
            //~ HELP write 'c.size()'
            n = ids.first(); //~ ERROR E0211: 'set[int]' has no method 'first'
            //~ HELP it has add, remove, contains, size, isEmpty
            n = n.size(); //~ ERROR E0211: 'int' has no methods; a seq, a set and a map have them
            n = ages.get("a"); //~ ERROR E0202: 'get' also needs the value for a missing key: 'm.get(k, d)'
            nums.append(1, 2); //~ ERROR E0202: 'append' takes 1 argument, found 2
            n = nums.size(1); //~ ERROR E0202: 'size' takes 0 arguments, found 1

            // A method that changes something is a statement, and one that gives a value is not.
            n = nums.append(1); //~ ERROR E0211: 'append' changes the collection and gives no value
            n = nums.popFront() + 1; //~ ERROR E0211: 'popFront' changes the sequence, so it must be the whole right side
            n += nums.popBack(); //~ ERROR E0211: 'popBack' changes the sequence
            while (nums.popFront() > 0) {} //~ ERROR E0211: 'popFront' changes the sequence
            nums.popFront(); //~ ERROR E0211: nothing uses the element that 'popFront' gives
            //~ HELP to drop the element, write 's.removeAt(0);'
            nums.size(); //~ ERROR E0211: nothing uses the value that 'size' gives
            n = Give().popFront(); //~ ERROR E0211: 'popFront' changes a variable; store this sequence in one first

            // The receiver must be something that can change.
            for (x in ages.values()) {
                for (group in default(seq[seq[int]])) {
                    group.append(x); //~ ERROR E0206: 'group' is the variable of a 'for' loop
                    n = group.popFront(); //~ ERROR E0206: 'group' is the variable of a 'for' loop
                }
            }
            missing.append(1); //~ ERROR E0102: undefined
            n = missing.last(); //~ ERROR E0102: undefined

            // Ghost values stay in ghost code.
            nums.append(past.size()); //~ ERROR E0452
            n = past.popFront(); //~ ERROR E0452
            past.append(nums.last());
        }
    }

    fun Give(): seq[int] { return nums; }
}
