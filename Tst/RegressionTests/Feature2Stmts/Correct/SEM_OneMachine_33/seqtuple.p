//XYZs sequences and type casting
event unit;
event seqpayload: seq[int];

machine Main {
	var l: seq[int];
    var i:int;
	var mac:machine;
	var t :(seq[int], int);
    start state init {
       entry {
			l.insert(0, 12);
			l.insert(0, 23);
			l.insert(0, 12);
			l.insert(0, 23);
			l.insert(0, 12);
			l.insert(0, 23);
			mac = new XYZ(l, 1);
			send mac, seqpayload, l;
	   }
    }
}

machine XYZ(ii: seq[int], payload_1: int) [buffer = queue] {
	var rec:seq[int];
	var i:int;
	start state init {
		entry {
			  assert( ii[0] == 23 );
		      assert( payload_1 == 1 );
		}
		on seqpayload goto XYZitnow;
	}
	
	state XYZitnow {
		entry (payload: seq[int]) {
		    rec = payload;
			i = rec.size() - 1;
			while(i >= 0)
			{
				assert(rec[i] == ii[i]);
				i = i - 1;
			}
		}
	}
}
