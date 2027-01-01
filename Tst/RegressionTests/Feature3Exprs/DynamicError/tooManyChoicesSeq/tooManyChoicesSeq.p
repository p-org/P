machine Main {
	start state S {
		entry {
		    var x: seq[int];
		    var y: int;
		    var i: int;

            i = 0;
            while (i < 10000) {
                x.insert(i, i);
                i = i + 1;
            }
            
		    y = choose(x); // OK
		    print f"y is {y}";
		    
            x.insert(i, i);
		    y = choose(x); // error
		    print f"y is {y}";
		}
	}
}
