// 1.7.7.  "null" event cannot be raised (parse error)

event E1;
machine Main [buffer = queue] {
    var XYZ: bool;  //init with "false"
    start state Real1_Init {
        entry {
			raise null;    //error
			raise E1;
	        }
		exit {   }
		on idle do {assert(false);}   //unreachable
	}
	fun Action2() {
		assert(false);
    }
}
