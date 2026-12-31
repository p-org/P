//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant field: held
//@ expect-property: invariant field_in_field: held
//@ expect-property: invariant whole: held
//@ expect-property: reachable last: reached
// `e.payload` is the whole payload, unless that is a record with a field called `payload`.
event eStep: (payload: int, extra: int);
event eBox: (payload: (payload: int, extra: int), id: int);
event ePair: (left: int, right: int);
machine Main {
  entry { send this, eStep, (payload = 1, extra = 5); }
  on eStep do (r) {
    send this, eBox, (payload = r, id = 7);
    send this, ePair, (left = r.payload, right = r.extra);
    if (r.payload < 3) { send this, eStep, r with (payload = r.payload + 1); }
  }
  ignore eBox, ePair;
}
invariant field: forall (e: eStep) :: e.payload <= 3 && e.extra == 5;
invariant field_in_field: forall (e: eBox) :: e.payload.payload < e.payload.extra && e.id == 7;
invariant whole: forall (e: ePair) :: e.payload == (left = e.left, right = 5) && e.payload.left > 0;
reachable last: exists (e: eStep) :: e.payload == 3;
test tc { system { Main }; main Main; }
