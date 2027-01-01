machine Main {
	start state S {
		entry {
			var x : bool;
			var y: set[int];
			var sq: seq[int];
			var z: set[seq[int]];
			var t: map[string, string];

			x = choose();
			y.add(110);
			y.add(123);
			y.add(111);
			y.remove(1111);
			y.add(111);
			
			assert y.size() == 3;
			assert !(1111 in y);
			
			z.add(default(seq[int]));
			z.add(sq);
			assert z.size() == 1;
			sq.insert(0, 1);
			z.add(sq);
			assert z.size() == 2;
			assert choose(z) in z;

			t["a"] = "b";
			t["a"] = "c";
			t["b"] = "x";
			t.remove(choose(t));
			assert t.size() == 1, f"sizeof t is {t.size()}";
		}
	}
}
