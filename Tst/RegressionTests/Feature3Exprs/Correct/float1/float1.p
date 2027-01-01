machine Main {
	start state S {
		entry {
			var x: float;
      		var y : map[int, float];
      		y[x to int] = 10.1;
			x = -10.1;
      		y[x to int] = x;
      		print f"{y[0]}:{y[x to int] + (1 to float)}:{x}\n";
			assert -x == 10.1;
		}
	}
}
