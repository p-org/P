//XYZs complex data types in assign/remove/insert: sequences, tuples, maps
//XYZs "index-out-of-bounds" error detection in Zinger and runtime
event E;
machine Main {
    var t : (a: seq [int], b: map[int, seq[int]]);
	var ts: (a: int, b: int);
	var tt: (int, int);
    var y : int;
	var tmp: int;
	var tmp1: int;
	var tmp2: (a: seq [any], b: map[int, seq[any]]);
	var tmp3: map[int, seq[int]];
	var s: seq[int];
    var s1: seq[any];
    var s2: seq[int];
    var i: int;
	var mac: machine;
	var m1: map[int,int];
	//TODO: write asgns for m2
	var m2: map[int,map[int,int]];
    var m3: map[int,bool];	
    start state S
    {
       entry
       {
	      /////////////////////////sequences:
		  s.insert(0, 1);
          s.insert(1, 2);
          s1 = s;
          s.removeAt(0);
		  assert(s.size() == 1);   //holds
          s.removeAt(0);
		  assert(s.size() == 0);   //holds	
		
		  s.insert(0, 5);
		  s.insert(0, 6);
		  assert (s[0] == 6);       //holds
		  assert (s[1] == 5);       //holds
		
		  s.removeAt(1);
		  assert (s.size() == 1);   //holds
		
		  if (false && (s[1] == 1)) {;};
		  if (true || (s[1] == 1)) {;};

		  raise halt;
       }
    }

    fun foo() : int
    {
       return 1;
    }

    fun GetT() : (a: seq [int], b: map[int, seq[int]])
    {
        return t;
    }

    fun IncY() : int
    {
       y = y + 1;
       return y;
    }
}

machine XYZ(ss: seq[int]) {
	start state init {
		entry {
			assert(ss[0] == 3);            //holds
		}
		
	}
}
