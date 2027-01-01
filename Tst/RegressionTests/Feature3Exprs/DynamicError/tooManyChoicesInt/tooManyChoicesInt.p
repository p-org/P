machine Main {
	start state S {
		entry {
		    var x: int;
		    var y: int;
		    
		    x = 10000;
		    y = choose(x); // OK
		    print f"y is {y}";
		    
		    x = 10001;
		    y = choose(x); // error
		    print f"y is {y}";
		}
	}
}
