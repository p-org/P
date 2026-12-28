// StaticError: hot/cold state temperatures are only legal in spec or scenario monitors,
// not in regular implementation machines.

machine BadMachine {
  start hot state Stuck {
    entry {
      goto Done;
    }
  }
  cold state Done {}
}
