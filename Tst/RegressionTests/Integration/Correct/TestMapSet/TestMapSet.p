  // Recreating set in map error

machine Main
{
  start state Init {
    entry {
      ReplicateMapSet();
    }
  }
}

fun ReplicateMapSet()
{
  var seqmap: map[seq[int], int]; // Creating example for comparison
  var mapmap: map[map[int, int], int];
  var setmap: map[set[int], int]; 

  seqmap[default(seq[int])] = 0;
  mapmap[default(map[int,int])] = 1;
  setmap[default(set[int])] = 2;

  print f"seqmap: {seqmap[default(seq[int])]}";
  print f"mapmap: {mapmap[default(map[int,int])]}";
  print f"setmap: {setmap[default(set[int])]}";
}
