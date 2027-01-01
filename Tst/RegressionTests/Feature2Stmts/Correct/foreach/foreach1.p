/********************************************************
 * This example explains the usage of foreach enumerator
 * ******************************************************/


 machine Main {
 	var ints: set[int];
    var tups: set[(a:int, b:int)];
    var intq: seq[int];
    var mapI: map[int, int];

 	start state Init {
 		entry {
 			var sum: int;

            // initialize the data structures
 			Initialize();

            // iterate over a set of integers
 			for(iter in ints)
 			{
 				sum = sum + iter;
 			}

            assert sum == 234, "Incorrect sum";
            // iterate over a set of tuples
            for(iterTup in tups)
            {
                assert iterTup.a < iterTup.b, "Incorrect entries in tuples";
            }

            // iterate over a seq of integers
            sum = 0;
            for(iter in intq)
            {
                sum = sum + iter;
            }

            assert sum == 234, "Incorrect sum";

            // We allow iterating over a set or a seq.
            // Hence to iterate over a map, we can use the `keys` or `values` primitive
            for(iter in mapI.keys())
            {
                assert iter in mapI, "Key should be in the map";
                mapI[iter] = 0;
            }
            // assert that all values are zero
            for(iter in mapI.values())
            {
                assert iter == 0, "All values must be zero!";
            }

            // You can mutate the collection while iterating over it.
            // This is because we are iterating over a clone of the collection.
            // assert that all values are zero
            for(iter in mapI.keys())
            {
                if(mapI[iter] == 0)
                    mapI.remove(iter);
            }

            assert mapI.size() == 0, "There should be no value in the map!";
 		}
 	}

    fun Initialize() {
        ints.add(100);
        ints.add(134);

        tups.add((a = 1, b = 4));
        tups.add((a=3, b=100));
        tups.add((a=4, b=44));

        intq.insert(0, 130);
        intq.insert(1, 4);
        intq.insert(2, 100);

        mapI.insertNew(100, 4);
        mapI.insertNew(23, 44);
        mapI.insertNew(55, 2222);
        mapI.insertNew(4, 66);
    }
 }

