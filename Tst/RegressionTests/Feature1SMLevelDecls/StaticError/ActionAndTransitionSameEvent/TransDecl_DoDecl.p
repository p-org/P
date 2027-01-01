event a : int;

machine Main [buffer = queue] {
	start state X1 {
		entry {
			foo(5);
		}

		on idle goto X2 with { }
		on a goto X1 with { }
		on a do { }
	}

	state X2 {}

	fun foo(x : int) {
		
	}
}
