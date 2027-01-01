machine Main {
	start state Init {
		entry {
			var x : string;
			x = f"{foo()}";
			assert true, foo();
			assert foo() == f"{foo()}", foo();
			assert x == foo();
		}

	}

	fun foo(): string
	{
		return "aa";
	}

}