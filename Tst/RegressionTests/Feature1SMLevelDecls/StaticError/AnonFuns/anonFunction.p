event a;
event b;
machine Main [buffer = queue] {
	start state X1 {
		entry {
			foo();
		}
		
		exit {

		}
		on idle goto X2 with { }
		on a goto X1 with { }
	}

	fun foo() {
		
	}
}

machine Sample2 [buffer = queue] {
	start state X1 {
		
		on idle do {}
	
	}

}
