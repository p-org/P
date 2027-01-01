machine Main {
	start state S {
		entry {
		    var x: int;
		    var y: int;
		    
		    x = choose(10000); // OK
		    print f"x is {x}";
		    
		    y = choose(10001); // error
		    print f"y is {y}";
		}
	}
}
