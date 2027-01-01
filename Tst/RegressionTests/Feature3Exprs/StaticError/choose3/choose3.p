machine Main {
	start state S {
		entry {
			var x : bool;
			var y: set[int];
			var z: seq[float];
			x = choose();
			y.add(110);
			y.add(123);
			y.add(111);
			y.remove(1111);

			z.insert(0, 111.111);
			z.insert(0, 13.111);
			z.insert(0, 14.1511);
			z.insert(0, 12.1114);

			assert x == true || x == false;
			assert choose(0) == 0 && choose(1) == 0;
			assert choose(10) < 10 && choose(10) >= 0;
			assert choose(y) in y;
			assert choose(z) < 115.0 && choose(z) > 1.11;
			assert choose(z) != choose(y);

		}
	}
}
