event a;
event b;
machine Main [buffer = queue] {
	start state X1 {
		entry {
			foo(5);

		}
		
		exit {

		}
		on idle goto X2 with { }
	}

	fun foo(x : int) {
		
	}
}