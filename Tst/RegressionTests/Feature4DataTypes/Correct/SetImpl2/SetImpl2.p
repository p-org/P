// Tests the correctness of set types

machine Main {
    var s: set[int];
	
    start state S
    {
       entry
       {
       		var i: int;
       		var total: int;
       		s.add(1);
       		s.add(2);
       		s.add(2);
       		s.add(3);
       		s.add(4);

       		while(i < s.size())
       		{
       			total = total + s[i];
       			i = i + 1;
       		}
       		assert total == 10;
       }
    }
}

