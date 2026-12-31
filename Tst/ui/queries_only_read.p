//@ mode: compile-fail
//@ flags: --collecting

// What a query evaluates for each element can come in any order, so it may only read.

event ePing: int;

fun digest(n: int): int;

fun bump(n: int): int {
    n = n + 1;
    return n;
}

fun checked(n: int): int {
    assert n > 0, "a positive number";
    return n;
}

fun viaAnnounce(n: int): int {
    announce ePing, n;
    return n;
}

fun viaSend(n: int, to_: machine): int {
    send to_, ePing, n;
    return n;
}

fun viaChoose(n: int): int {
    return choose(n);
}

fun twice(n: int): int {
    return viaChoose(n) + 1;
}

fun viaReceive(n: int): int {
    receive {
        case ePing: (m: int) {
            return m;
        }
    }
    return n;
}

fun viaPrint(n: int): int {
    print "n";
    return n;
}

pure notPure(n: int): bool = exists (x in {n}) :: x > 0;

machine Main {
    var nums: seq[int];
    var count: int;
    var ok: bool;

    fun remember(n: int): int {
        count = n;
        return n;
    }

    fun recall(n: int): int {
        return count + n;
    }

    start state S {
        entry {
            // These only read, or change what is their own.
            nums = [bump(x) for x in nums];
            nums = [checked(x) for x in nums];
            nums = [recall(x) for x in nums];
            ok = forall (x in nums) :: notPure(x);

            // A choice before the elements is an ordinary one.
            nums = [x for x in [choose(3), viaChoose(2)]];
            nums = [i for i in 0 ..< choose(3)];

            nums = [viaAnnounce(x) for x in nums]; //~ ERROR E0315: what is evaluated for each element only reads, but this announces an event
            nums = [viaSend(x, this) for x in nums]; //~ ERROR E0315: what is evaluated for each element only reads, but this sends an event
            nums = [viaChoose(x) for x in nums]; //~ ERROR E0315: what is evaluated for each element only reads, but this makes a choice; use a loop instead
            nums = [twice(x) for x in nums]; //~ ERROR E0315: what is evaluated for each element only reads, but this makes a choice; use a loop instead
            nums = [viaReceive(x) for x in nums]; //~ ERROR E0315: what is evaluated for each element only reads, but this waits for an event
            nums = [viaPrint(x) for x in nums]; //~ ERROR E0315: what is evaluated for each element only reads, but this prints something
            nums = [remember(x) for x in nums]; //~ ERROR E0315: what is evaluated for each element only reads, but this changes the field 'count'
            nums = [digest(x) for x in nums]; //~ ERROR E0315: what is evaluated for each element only reads, but this calls the foreign function 'digest', and nobody can tell what that does
            nums = [choose(x) for x in nums]; //~ ERROR E0315: what is evaluated for each element only reads, but this makes a choice; use a loop instead
            nums = [x for x in nums if $]; //~ ERROR E0315: what is evaluated for each element only reads, but this makes a choice; use a loop instead
            nums = [x for x in nums if viaChoose(x) > 0]; //~ ERROR E0315: what is evaluated for each element only reads, but this makes a choice; use a loop instead
            ok = forall (x in nums) :: $; //~ ERROR E0315: what is evaluated for each element only reads, but this makes a choice; use a loop instead
            ok = exists (x in nums) :: new Other() == this; //~ ERROR E0315: what is evaluated for each element only reads, but this creates a machine
            ok = forall (x in nums) :: exists (y in 0 ..< choose(3)) :: x > y; //~ ERROR E0315: what is evaluated for each element only reads, but this makes a choice; use a loop instead
            nums = [x for x in [viaPrint(y) for y in nums]]; //~ ERROR E0315: what is evaluated for each element only reads, but this prints something
            if (forall (x in nums) :: $) { //~ ERROR E0315: what is evaluated for each element only reads, but this makes a choice; use a loop instead
                assert exists (x in nums) :: choose(2) == x, f"{[choose(3) for x in nums]}"; //~ ERROR E0315: what is evaluated for each element only reads, but this makes a choice; use a loop instead
                //~ ERROR E0315: what is evaluated for each element only reads, but this makes a choice; use a loop instead
            }
        }
        ignore ePing;
    }
}

machine Other {
    start state S {}
}
