machine Main {
	fun F() : int {
	    if ($) {
		    return 0;
		} else {
		    return 1;
		}
	}
	fun foo() : int
    {
       return 1;
    }
	
	var t: (a: seq [int], b: map[int, seq[int]]);
	var i: int;
	
    start state S {
	    entry {

			t.a.insert(0, 2);
			t.a.insert(1, 2);
			i = F();
			t.a.removeAt(i);                 //no memory leak
			
			//t.a -= (foo());          //memory leak due to this line
		}
	}
}
