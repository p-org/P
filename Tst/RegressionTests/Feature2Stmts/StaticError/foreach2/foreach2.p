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
      var iterTup: (int, int);
 			var sum: int;


      // iterate over a set of integers
 			for(iter in ints)
 			{
 				sum = sum + iter;
 			}

      assert sum == 234, "Incorrect sum";
      // iterate over a set of tuples
      for(iterTup_2 in tups)
      {
          iterTup = iterTup_2;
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
 }

